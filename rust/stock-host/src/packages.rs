//! The operator path into the strategy registry: `stockctl packages`
//! (`plan/S8.md` §C, IMP-30 §5/§6, IMP-95 §2/§3).
//!
//! `stock_strategy::registry::store` decides what may be registered and what
//! may be activated; `stock_domain::sqlite::registry` stores it. Neither opens
//! a file. This module is the composition that does — onto `runtime.sqlite`,
//! the file `stock-runtime` owns — so that the set a runtime reads back with
//! [`store::load_active`] can be put there by an operator:
//!
//! | function | what it does |
//! |---|---|
//! | [`register`] | compiles each `strategy.toml` and records it ([`store::register`]: content-addressed, idempotent, in custody) |
//! | [`activate`] | swaps in the full desired set of registered packages, each in its own state ([`store::activate`]: compare-and-swap on the expected revision) |
//! | [`list`] | reads the active pointer and its members, read-only |
//! | [`rollback`] | re-activates an earlier revision's membership ([`store::rollback_to`]) |
//! | [`handover`] | reads, without claiming anything, what stands between the active set and a new version of a strategy, and the operator sequence of the handover the canon defines |
//! | [`supersede`] | closes the open candidates of a strategy's deployed version `SUPERSEDED` by a registered new version, linked to it with who decided it — refused while that version owns a lot (a version held `NO_NEW` beside it keeps its own) or anything works toward an order |
//!
//! The package gates are the store's. Only a [`VerifiedPackage`] can enter a
//! draft, and the only producer of one is [`load_spkg`], so an activation here
//! re-verifies each stored artifact against the source it carries;
//! [`store::activate`] verifies the registered rows once more before the
//! pointer moves.
//!
//! # The membership gates
//!
//! A deployment set says which package *new* work uses; lots and candidates
//! already opened keep the package they were opened under. Two changes of
//! membership would strand them, and one would undo a terminal decision, so
//! [`activate`] and [`rollback`] compare the proposed set with the current
//! revision before the compare-and-swap:
//!
//! * a strategy the proposed set **drops** or **re-versions** while it still
//!   has open lots (`open_positions`, `qty_raw <> 0`, or a lot its management
//!   still holds — `position_state` not `CLOSED`, an entry still working before
//!   its first fill) or open candidates (`candidate_record`,
//!   `state <> 'CLOSED'`) on a package the proposed set no longer loads — its
//!   member or a version it holds beside it — is [`PackagesError::OpenOwners`];
//! * a package that any revision ever deployed as `RETIRED` cannot be deployed
//!   `ACTIVE` or `NO_NEW` again ([`PackagesError::RetiredTerminal`]): `RETIRED`
//!   is terminal (IMP-30 §6, `migrations/registry.sql`), and a new version is a
//!   new package;
//! * `RETIRED` itself is the store's gate: refused while the strategy still
//!   owns open lots ([`OpenLots`]).
//!
//! # Handing a strategy to a new version
//!
//! The canon: a strategy is `활성` (new risk, its version managing), `신규 중단`
//! (`NO_NEW`: no new risk, what is open kept on its version) or `종료`
//! (`RETIRED`, nothing open) (`STRATEGY.md` §3-5); a position stays on the
//! strategy, scenario and PM version it entered under; an open candidate
//! keeps its pin and lifecycle — a new package is never applied to it
//! silently, and `NO_NEW` still expires it (`plan/S8.md` "상태 있는 모듈은 어떤
//! 시점에 교체 가능한가"). A revision deploys one package per strategy as its
//! member — the version new work uses — and may hold older versions of it
//! `NO_NEW` beside an `ACTIVE` member (FIX-1025 C6(c), owner 2026-10-25), so a
//! strategy that still owns open lots or candidates hands over in one revision:
//!
//! 1. register the new version (`register`);
//! 2. `activate <strategy>@<old>=NO_NEW <strategy>@<new> …`: the new version
//!    takes the new entries; the old one, held, discovers nothing, its
//!    candidates expire at their Horizon and its lots run to their exits on
//!    their own pins and rules;
//! 3. once [`handover`] shows the held version owns nothing
//!    ([`HandoverReport::held`]), a later activation leaves it out.
//!
//! When the old version owns open candidates and no lot, [`supersede`] is the
//! other path — the explicit event `plan/S8.md` allows for an open
//! candidate, which 대표님 chose on 2026-10-05 for S04 1.3.0 before the first
//! start. Each open candidate of the old version closes `SUPERSEDED` through
//! the lifecycle kernel's own transition ([`CandidateRegistry::close`]),
//! written as the durable tick writes a candidate; `candidate_supersession`
//! links it to the new version's registered package with the actor and the
//! instant; nothing is carried over — the new version discovers its own
//! candidates. Then step 4. A lot is never superseded: it stays on the
//! version it entered under, so a strategy with an open lot drains.
//!
//! [`handover`] states where a deployment stands on these paths. One other
//! the canon names is not built and is 대표님's to decide
//! ([`HandoverReport::owner_decisions`]): an open candidate carried
//! over to the new pin with its thesis kept (re-pinned after its thesis,
//! expiry and reservations are checked). It reads the file at this build's
//! generation only ([`PackagesError::SchemaGeneration`] otherwise): a runtime
//! of this build migrates it at its first boot.
//!
//! # The file is the runtime's
//!
//! Writes happen while the platform is stopped, under the runtime's own writer
//! lease ([`WriterId::StockRuntime`]), and leave the file as a clean stop does:
//!
//! * **Never created.** `runtime.sqlite` appearing in the state root is part
//!   of the cutover — `stockbot/shared/legacy_retirement.py` latches the legacy
//!   fence on its mere existence — so only `stock-runtime`'s first boot creates
//!   it. A missing file is [`PackagesError::RuntimeDbMissing`], and the writer
//!   opens it through an SQLite URI with `mode=rw`, so a file that disappears
//!   between the check and the open is not recreated either.
//! * **Never migrated.** A generation other than
//!   [`sqlite::RUNTIME_SCHEMA_VERSION`] is [`PackagesError::SchemaGeneration`].
//!   The runtime migrates its file with repairs only it can supply
//!   (`open_with_wal_repairing`, the generation-7 fee-basis restatement); a
//!   migration from here would carry the step without the repair.
//! * **Never taken over.** Only a released lease — the row
//!   [`WriterConnection::release_lease`] leaves, `pid = 0` — is claimed. A
//!   lease row that still names a process is refused whether or not its
//!   heartbeat has expired: a live writer is running, or a dead one left the
//!   evidence of an unclean stop that the runtime's next boot reports as
//!   `dirty_restart`, and a claim-and-release here would erase it. The claim
//!   itself is [`sqlite::open_with_wal_at`], at a clock reading taken
//!   immediately before it, which also refuses a live lease that appeared
//!   after the check.
//! * **Always released.** The lease is released after the command, whether it
//!   succeeded, was refused or panicked (a drop guard), so a registry command
//!   never costs the next boot the lease TTL.
//! * **No open order to count.** A released lease is the end of the runtime's
//!   shutdown plan, which holds the lease while pending orders, reservations
//!   or unacknowledged execution frames remain
//!   (`HostService::advance_shutdown`). So against the only lease state these
//!   commands accept, counting open lots is the whole of `STRATEGY.md` §3-5's
//!   "잔여 포지션·주문 0" condition for `RETIRED`. [`supersede`] counts the
//!   working orders all the same, by the runtime's own definition of pending
//!   work: there the lease is the argument and the count is the check.
//!
//! While the lease is held no other writer that goes through the lease can
//! commit to the file, which is what makes every count above and the swap it
//! justifies one decision.
//!
//! # One context for compiling and for verifying
//!
//! A package freezes the compiler and engine versions it was compiled under
//! into `dependency_versions`, and [`load_spkg`] recompiles its source under the
//! caller's context, so the context an operator registers under and the one a
//! runtime verifies under must be the same pair. [`context`] is that pair's one
//! definition in this crate.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use stock_data::error::KernelError;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use stock_domain::sqlite::registry::{self, PackageRecordRow};
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterConnection, WriterId};
use stock_strategy::ir::{CompileContext, CompiledPackage, RuntimeState};
use stock_strategy::lifecycle::{
    CandidateRecordWire, CandidateRegistry, CandidateTerminalWire, LifecycleError,
};
use stock_strategy::lower::Artifacts;
use stock_strategy::registry::store::{self, DeploymentSetDraft, OpenPositionCount, RegistryError};
use stock_strategy::{
    COMPILER_VERSION, CompileError, ENGINE_VERSION, VerifiedPackage, compile_and_lower,
    decode_spkg, load_spkg,
};

/// File name of the runtime's state database inside a state directory — the
/// file `stock-runtime` opens as its writer.
pub const RUNTIME_DATABASE: &str = "runtime.sqlite";

/// `deployment_set.reason` of a revision written by [`activate`].
/// [`store::rollback_to`] writes its own (`rollback to revision N`).
pub const ACTIVATE_REASON: &str = "stockctl packages activate";

/// `candidate_supersession.reason` of a link written by [`supersede`].
pub const SUPERSEDE_REASON: &str = "stockctl packages supersede";

/// Open lots of one strategy: rows of `open_positions` it manages that still
/// hold shares, and lots its management still holds — `position_state` rows
/// pinned to it that are not `CLOSED` — counted once each. A closed lot keeps
/// its row at zero shares (the lot ledger lists every lot, open and closed), and
/// any non-zero quantity counts, so a stored value the runner would not call
/// open still blocks the change instead of admitting it. The managed half is the
/// lot whose entry still works before its first fill: a scan's entry is held by
/// its open candidate, a person's (`plan/impl/STAGE-BOUNDARIES.md` §9-3,
/// `HUMAN_MANUAL`) has no candidate, and its fill would land on a pin no set
/// loads (`ORPHAN_LOT`, lead 6e X4 2026-10-14).
const OPEN_LOTS: &str = "SELECT count(*) FROM (\
     SELECT position_id FROM open_positions \
      WHERE management_owner_strategy = ?1 AND qty_raw <> 0 \
     UNION \
     SELECT position_id FROM position_state \
      WHERE json_extract(state_json, '$.pin.management_owner_strategy') = ?1 \
        AND json_extract(state_json, '$.phase') IS NOT 'CLOSED')";

/// The lots [`OPEN_LOTS`] counts, each row with the package hash its pin names (`NULL` when
/// the managed row's pin names none): a lot held in both tables answers twice.
const OPEN_LOT_PINS: &str = "SELECT position_id, package_hash FROM open_positions \
      WHERE management_owner_strategy = ?1 AND qty_raw <> 0 \
     UNION ALL \
     SELECT position_id, json_extract(state_json, '$.pin.package_hash') FROM position_state \
      WHERE json_extract(state_json, '$.pin.management_owner_strategy') = ?1 \
        AND json_extract(state_json, '$.phase') IS NOT 'CLOSED'";

/// Open candidates of one strategy (`candidate_record` rows that are not `CLOSED` — a closed
/// candidate is final and cannot be revived), by the version they are pinned to.
const OPEN_CANDIDATE_VERSIONS: &str = "SELECT strategy_version, count(*) FROM candidate_record \
     WHERE strategy_id = ?1 AND state <> 'CLOSED' GROUP BY strategy_version";

/// A strategy's open candidates by pinned version, state and entry state, with the
/// oldest discovery of each group.
const OPEN_CANDIDATE_GROUPS: &str = "SELECT strategy_version, state, coalesce(entry_state, ''), \
     count(*), min(created_at_ns) FROM candidate_record WHERE strategy_id = ?1 \
     AND state <> 'CLOSED' GROUP BY strategy_version, state, entry_state \
     ORDER BY strategy_version, state, entry_state";

/// The runtime's pending work, as its shutdown plan counts it before it
/// releases the lease (`service/durable.rs` `counts`): orders not final and
/// buys not yet handed to execution — neither table names a strategy — …
const PENDING_ORDERS: &str = "SELECT (SELECT count(*) FROM open_orders WHERE state NOT IN \
     ('FILLED','CANCELLED','REJECTED')) + (SELECT count(*) FROM pending_buys)";
/// … capital reservations neither released nor deployed …
const LIVE_RESERVATIONS: &str = "SELECT count(*) FROM capital_reservations \
     WHERE state NOT IN ('REJECT','COMMITTED','RELEASED','EXPIRED')";
/// … and execution frames the peer has not acknowledged.
const UNACKED_FRAMES: &str =
    "SELECT count(*) FROM ipc_outbox WHERE channel = 'EXECUTION' AND acked_at_ns IS NULL";

/// Instruments something works toward an order on: an order not final or a buy not yet handed to
/// execution ([`PENDING_ORDERS`]' rows, which name an instrument and no strategy).
const WORKING_INSTRUMENTS: &str = "SELECT instrument_id FROM open_orders WHERE state NOT IN \
     ('FILLED','CANCELLED','REJECTED') UNION SELECT instrument_id FROM pending_buys";

/// Instruments one strategy holds an open lot on — the lots [`OPEN_LOTS`] counts.
const OPEN_LOT_INSTRUMENTS: &str = "SELECT instrument_id FROM open_positions \
      WHERE management_owner_strategy = ?1 AND qty_raw <> 0 \
     UNION \
     SELECT instrument_id FROM position_state \
      WHERE json_extract(state_json, '$.pin.management_owner_strategy') = ?1 \
        AND json_extract(state_json, '$.phase') IS NOT 'CLOSED'";

/// Live capital reservations ([`LIVE_RESERVATIONS`]) that back neither an order not final nor a
/// pending buy: money held toward an order no instrument row shows.
const UNBACKED_RESERVATIONS: &str = "SELECT count(*) FROM capital_reservations \
     WHERE state NOT IN ('REJECT','COMMITTED','RELEASED','EXPIRED') \
       AND reservation_id NOT IN (SELECT intent_id FROM open_orders \
            WHERE state NOT IN ('FILLED','CANCELLED','REJECTED')) \
       AND reservation_id NOT IN (SELECT reservation_id FROM pending_buys)";

/// Every candidate with its row version, as the runner restores them
/// (`service/durable/runner.rs` `runner_state`).
const CANDIDATE_ROWS: &str =
    "SELECT record_json, row_version FROM candidate_record ORDER BY candidate_id";

/// The durable tick's write of a candidate that moved
/// (`service/durable/tick.rs` `write_lifecycle`): the row read at
/// `row_version` ?9 becomes ?5 = ?9 + 1, or nothing is written.
const CANDIDATE_UPDATE: &str = "UPDATE candidate_record SET state=?2, entry_state=?3, \
     revision=?4, row_version=?5, terminal_reason=?6, ended_at_ns=?7, record_json=?8 \
     WHERE candidate_id=?1 AND row_version=?9";

/// One link of [`supersede`] (`migrations/candidate_supersession.sql`).
const SUPERSESSION_INSERT: &str = "INSERT INTO candidate_supersession (candidate_id, \
     strategy_id, from_version, to_version, to_package_id, decided_at_ns, actor, reason) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";

/// Links an earlier [`supersede`] wrote from one version to another.
const SUPERSEDED_BEFORE: &str = "SELECT count(*) FROM candidate_supersession \
     WHERE strategy_id = ?1 AND from_version = ?2 AND to_version = ?3";

/// Why a `stockctl packages` command did not do what it was asked.
///
/// Each variant has a stable [`code`](PackagesError::code) — what `stockctl`
/// prints as `reason` — and a message for the operator. Every variant but
/// [`PackagesError::LeaseRelease`] after a completed command leaves the active
/// pointer where it was before the command.
#[derive(Debug, thiserror::Error)]
pub enum PackagesError {
    /// The command line does not name a valid command.
    #[error("{0}")]
    Usage(String),
    /// The host clock could not be read, so nothing could be timestamped.
    #[error("the host clock could not be read: {0}")]
    Clock(String),
    /// The principal running the command could not be read from the OS.
    #[error("{0}")]
    Identity(String),
    /// A source file could not be read.
    #[error("cannot read {path}: {error}")]
    SourceUnreadable {
        /// The path as given.
        path: String,
        /// What the filesystem said.
        error: std::io::Error,
    },
    /// The compiler refused a package. Nothing of the command was registered.
    #[error("{origin}: {}/{}: {error}", .error.stage().code(), .error.code())]
    CompileRefused {
        /// The source, or the stored package, that was compiled.
        origin: String,
        /// The refusal, with the stage that owns it. Boxed: it is the largest
        /// payload and would size every `Result` this module returns.
        error: Box<CompileError>,
    },
    /// There is no `runtime.sqlite` the runtime has initialised.
    #[error(
        "{path} {detail}; stock-runtime creates it on its first boot and this command never does"
    )]
    RuntimeDbMissing {
        /// The database path.
        path: String,
        /// Whether it is absent or was never initialised.
        detail: &'static str,
    },
    /// The file is of a schema generation this build does not write.
    #[error(
        "{path} is schema generation {found}, this build is generation {expected}; \
         only stock-runtime migrates its file"
    )]
    SchemaGeneration {
        /// The database path.
        path: String,
        /// `PRAGMA user_version` as found.
        found: i64,
        /// [`sqlite::RUNTIME_SCHEMA_VERSION`].
        expected: i64,
    },
    /// The runtime's writer lease is not released.
    #[error(
        "runtime.sqlite's writer lease is held by {holder}. Stop the platform with `stockctl \
         stop` first; if the runtime exited without releasing it, start and stop the platform \
         once so the runtime recovers the file. A lease is never taken over from here"
    )]
    LeaseHeld {
        /// Who the lease row names.
        holder: String,
    },
    /// `strategy_id@version` names no registered package.
    #[error("{package} is not registered; register its strategy.toml first")]
    NotRegistered {
        /// The package as the operator named it.
        package: String,
    },
    /// One `strategy_id@version` would name two different packages.
    #[error(
        "{package} is held by {held_by}; one strategy_id@version names exactly one package, so \
         a changed package needs a new version"
    )]
    DuplicatePackage {
        /// The contested identity.
        package: String,
        /// The package that holds it.
        held_by: String,
    },
    /// The package must not execute on this build (IN-0075), or the draft
    /// refused it.
    #[error("strategy {strategy_id} is not ready to activate: {reason}")]
    NotReady {
        /// Strategy whose member was refused.
        strategy_id: String,
        /// Which fact disagreed.
        reason: String,
    },
    /// `RETIRED` was requested while the strategy still owns open lots.
    #[error("strategy {strategy_id} cannot retire while it still owns {count} open lot(s)")]
    RetireWithOpenPositions {
        /// Strategy that was asked to retire.
        strategy_id: String,
        /// Open lots it still manages.
        count: u64,
    },
    /// The proposed set drops or re-versions a strategy that still has open
    /// lots or open candidates.
    #[error(
        "strategy {strategy_id} {change} while it still has {open_lots} open lot(s) and \
         {open_candidates} open candidate(s); keep its current package in the set until both are \
         zero"
    )]
    OpenOwners {
        /// The strategy that would be left without its package.
        strategy_id: String,
        /// What the proposed set does to it.
        change: String,
        /// Its `open_positions` rows with shares.
        open_lots: u64,
        /// Its `candidate_record` rows that are not `CLOSED`.
        open_candidates: u64,
    },
    /// [`supersede`] was asked for a strategy that still owns open lots: a lot
    /// stays on the version it entered under, so the strategy drains instead.
    #[error(
        "strategy {strategy_id} still owns {count} open lot(s), and a lot stays on the version it \
         entered under: drain it instead (the old version NO_NEW, the runtime until no lot is \
         open), or wait for the lots to close"
    )]
    OpenLots {
        /// The strategy whose candidates were to be superseded.
        strategy_id: String,
        /// Its `open_positions` rows with shares.
        count: u64,
    },
    /// [`supersede`] was asked while something still works toward an order.
    #[error("strategy {strategy_id}'s candidates are not superseded while {detail}")]
    WorkingOrders {
        /// The strategy whose candidates were to be superseded.
        strategy_id: String,
        /// What is working, counted.
        detail: String,
    },
    /// [`supersede`] named a version the active set does not deploy.
    #[error(
        "{package} is not its strategy's deployed version ({current}); only the deployed \
         version's candidates are superseded, by the version that replaces it"
    )]
    NotCurrent {
        /// `strategy_id@version` as the operator named it.
        package: String,
        /// What the active set deploys instead.
        current: String,
    },
    /// The candidate lifecycle kernel refused a transition. Nothing was written.
    #[error("the candidate lifecycle refused ({}): {}", .0.code(), .0)]
    Lifecycle(Box<LifecycleError>),
    /// A package once deployed `RETIRED` was proposed `ACTIVE` or `NO_NEW`.
    #[error(
        "{package} was deployed RETIRED in revision {retired_in}, and RETIRED is terminal: it \
         cannot be {state} again. Register a new version to deploy the strategy again"
    )]
    RetiredTerminal {
        /// `strategy_id@version`.
        package: String,
        /// The state that was proposed.
        state: String,
        /// The first revision that retired it.
        retired_in: u64,
    },
    /// The expected revision is no longer the active one.
    #[error(
        "expected revision {expected} is not active, revision {actual} is (0 = nothing \
         activated); `stockctl packages list` shows the current revision"
    )]
    StaleRevision {
        /// What the command planned against.
        expected: u64,
        /// What the pointer names.
        actual: u64,
    },
    /// A rollback target that was never activated.
    #[error("revision {revision} was never activated")]
    UnknownRevision {
        /// The requested target, as given.
        revision: String,
    },
    /// The ledger contradicts itself. Nothing repairs it from here.
    #[error("strategy registry is inconsistent: {reason}")]
    Corrupt {
        /// What did not agree.
        reason: String,
    },
    /// The storage layer refused or failed.
    #[error(transparent)]
    Storage(DomainError),
    /// The builtin registries of this build did not build.
    #[error("builtin registries: {0}")]
    Registries(KernelError),
    /// The lease could not be released after the command.
    #[error("{outcome}, but runtime.sqlite's writer lease was not released: {error}")]
    LeaseRelease {
        /// What the command itself did.
        outcome: String,
        /// Why the release failed.
        error: DomainError,
    },
}

impl PackagesError {
    /// Stable reason code, printed as `reason`.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Usage(_) => "USAGE",
            Self::Clock(_) => "CLOCK",
            Self::Identity(_) => "IDENTITY",
            Self::SourceUnreadable { .. } => "SOURCE_UNREADABLE",
            Self::CompileRefused { .. } => "COMPILE_REFUSED",
            Self::RuntimeDbMissing { .. } => "RUNTIME_DB_MISSING",
            Self::SchemaGeneration { .. } => "SCHEMA_GENERATION",
            Self::LeaseHeld { .. } => "LEASE_HELD",
            Self::NotRegistered { .. } => "NOT_REGISTERED",
            Self::DuplicatePackage { .. } => "DUPLICATE_PACKAGE",
            Self::NotReady { .. } => "NOT_READY",
            Self::RetireWithOpenPositions { .. } => "RETIRE_WITH_OPEN_POSITIONS",
            Self::OpenOwners { .. } => "OPEN_OWNERS",
            Self::OpenLots { .. } => "OPEN_LOTS",
            Self::WorkingOrders { .. } => "WORKING_ORDERS",
            Self::NotCurrent { .. } => "NOT_CURRENT",
            Self::Lifecycle(_) => "LIFECYCLE_REFUSED",
            Self::RetiredTerminal { .. } => "RETIRED_TERMINAL",
            Self::StaleRevision { .. } => "STALE_REVISION",
            Self::UnknownRevision { .. } => "UNKNOWN_REVISION",
            Self::Corrupt { .. } => "CORRUPT",
            Self::Storage(_) => "STORAGE",
            Self::Registries(_) => "REGISTRIES",
            Self::LeaseRelease { .. } => "LEASE_RELEASE",
        }
    }
}

/// The context packages are compiled and verified under: the builtin
/// registries, [`COMPILER_VERSION`] and [`ENGINE_VERSION`].
///
/// Every command here uses it, and the Shadow runner's boot is to build the
/// context it passes to [`store::load_active`] with this same function (the
/// runner wave after this one wires it): a package frozen under another
/// compiler or engine version is `NOT_READY` there, never a quiet match.
/// `created_at_ns` reaches only `manifest.json`; verification does not depend
/// on it.
pub fn context(created_at_ns: i64) -> Result<CompileContext<'static>, PackagesError> {
    CompileContext::builtin(COMPILER_VERSION, ENGINE_VERSION, created_at_ns)
        .map_err(PackagesError::Registries)
}

/// `strategy_id@version`: how an operator names one registered package.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PackageRef {
    /// `package_record.strategy_id`.
    pub strategy_id: String,
    /// `package_record.version`.
    pub version: String,
}

impl PackageRef {
    /// Parses `strategy_id@version`. Both halves must be non-blank and the
    /// token must hold exactly one `@`; nothing is trimmed or defaulted.
    pub fn parse(token: &str) -> Result<PackageRef, PackagesError> {
        match token.split_once('@') {
            Some((strategy_id, version))
                if !strategy_id.trim().is_empty()
                    && !version.trim().is_empty()
                    && !version.contains('@') =>
            {
                Ok(PackageRef {
                    strategy_id: strategy_id.to_owned(),
                    version: version.to_owned(),
                })
            }
            _ => Err(PackagesError::Usage(format!(
                "`{token}` is not <strategy_id>@<version>"
            ))),
        }
    }
}

impl fmt::Display for PackageRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.strategy_id, self.version)
    }
}

/// One member of the set [`activate`] deploys: `strategy_id@version[=STATE]`,
/// the state `ACTIVE` when omitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The registered package.
    pub package: PackageRef,
    /// The state it is deployed in (IMP-30 §6).
    pub state: RuntimeState,
}

impl Member {
    /// Parses `strategy_id@version` or `strategy_id@version=STATE`, where
    /// `STATE` is `ACTIVE`, `NO_NEW` or `RETIRED`.
    pub fn parse(token: &str) -> Result<Member, PackagesError> {
        let (package, state) = match token.split_once('=') {
            None => (token, RuntimeState::Active),
            Some((package, code)) => (
                package,
                store::runtime_state_from_code(code).ok_or_else(|| {
                    PackagesError::Usage(format!(
                        "`{token}`: `{code}` is not ACTIVE, NO_NEW or RETIRED"
                    ))
                })?,
            ),
        };
        Ok(Member {
            package: PackageRef::parse(package)?,
            state,
        })
    }
}

impl fmt::Display for Member {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}={}",
            self.package,
            store::runtime_state_code(self.state)
        )
    }
}

/// One member of a deployment revision, as `stockctl packages` prints it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MemberView {
    /// `strategy_id@version` — the package half of an [`activate`] token.
    pub strategy: String,
    /// `ACTIVE`, `NO_NEW` or `RETIRED` (IMP-30 §6).
    pub state: String,
    /// Content address of the deployed package.
    pub package_hash: String,
    /// An older version the revision holds `NO_NEW` beside its strategy's member (FIX-1025
    /// C6(c)); printed only when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

/// One deployment revision and its members, in `strategy_id` order, then the versions it holds
/// beside them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeploymentView {
    /// The revision.
    pub revision: u64,
    /// Its members.
    pub members: Vec<MemberView>,
}

/// What [`list`] reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ListReport {
    /// The revision the active pointer names; `None` when nothing has ever been
    /// activated — which is not an activated revision without members.
    pub active: Option<DeploymentView>,
}

/// One group of a strategy's open candidates ([`HandoverReport`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OpenCandidateGroup {
    /// The version the candidates are pinned to.
    pub version: String,
    /// `DISCOVERED` · `OBSERVING` · `SCENARIO_READY`.
    pub state: String,
    /// The entry state; `""` before a scenario.
    pub entry_state: String,
    /// How many.
    pub count: u64,
    /// The oldest one's discovery instant.
    pub oldest_created_at_ns: i64,
}

/// What [`handover`] reads (module doc, "Handing a strategy to a new
/// version").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HandoverReport {
    /// `strategy_id@version` asked about.
    pub target: String,
    /// Whether it is registered.
    pub target_registered: bool,
    /// The active revision, when one is.
    pub active_revision: Option<u64>,
    /// The strategy's member of it, when it has one.
    pub current: Option<MemberView>,
    /// The older versions of the strategy the revision holds `NO_NEW` beside its member, each
    /// with what it still owns: one that owns nothing can leave the set.
    pub held: Vec<HeldVersion>,
    /// The strategy's open candidates, any version.
    pub open_candidates: Vec<OpenCandidateGroup>,
    /// The strategy's open lots.
    pub open_lots: u64,
    /// What would refuse `activate <target>` now; empty = it is admitted.
    pub blocked_by: Vec<String>,
    /// The drain's next steps from here, in order.
    pub steps: Vec<String>,
    /// The other path from here, when there is one: no lot is open, so the
    /// open candidates can be closed `SUPERSEDED` instead of drained
    /// ([`supersede`], module doc).
    pub alternatives: Vec<String>,
    /// What the canon leaves to 대표님 (module doc).
    pub owner_decisions: Vec<String>,
}

/// One older version a revision holds beside its strategy's member ([`HandoverReport::held`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HeldVersion {
    /// `strategy_id@version`.
    pub strategy: String,
    /// Content address of the held package.
    pub package_hash: String,
    /// Open lots pinned to it.
    pub open_lots: u64,
    /// Open candidates pinned to its version.
    pub open_candidates: u64,
}

/// Whether [`register`] wrote a package or found it already recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Registration {
    /// The package and its `COMPILED` event were written.
    Registered,
    /// The same package was already registered; nothing was written.
    AlreadyRegistered,
}

/// One source of a [`register`] command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RegisteredPackage {
    /// The path as given.
    pub source: String,
    /// `strategy_id@version`.
    pub strategy: String,
    /// Content address the registry holds it under.
    pub package_hash: String,
    /// Written now, or already there.
    pub outcome: Registration,
}

/// What [`register`] did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RegisterReport {
    /// [`COMPILER_VERSION`] — what the packages were compiled under.
    pub compiler_version: &'static str,
    /// [`ENGINE_VERSION`].
    pub engine_version: &'static str,
    /// One entry per source, in command order.
    pub packages: Vec<RegisteredPackage>,
}

/// What [`activate`] did.
///
/// The compare-and-swap has happened whenever this report exists. `active` is
/// that revision read back; if the read-back failed, `active` is `None` and
/// `readback_error` says why — the pointer moved all the same.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActivateReport {
    /// The revision that was active before; `None` when nothing was.
    pub previous_revision: Option<u64>,
    /// The revision the active pointer names now.
    pub revision: u64,
    /// That revision, read back.
    pub active: Option<DeploymentView>,
    /// Why the read-back failed, when it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readback_error: Option<String>,
}

/// What [`rollback`] did. `active` and `readback_error` as in
/// [`ActivateReport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RollbackReport {
    /// The revision that was active before; `None` when nothing was.
    pub previous_revision: Option<u64>,
    /// The revision whose membership was re-activated.
    pub target_revision: u64,
    /// The new revision the active pointer names now, carrying the target's
    /// membership.
    pub revision: u64,
    /// That revision, read back.
    pub active: Option<DeploymentView>,
    /// Why the read-back failed, when it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readback_error: Option<String>,
}

/// One group of the candidates [`supersede`] closed, as they were before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SupersededGroup {
    /// `DISCOVERED` · `OBSERVING` · `SCENARIO_READY`.
    pub state: String,
    /// The entry state; `""` before a scenario.
    pub entry_state: String,
    /// How many.
    pub count: u64,
}

/// What [`supersede`] did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SupersedeReport {
    /// `strategy_id@version` whose open candidates were closed.
    pub superseded: String,
    /// `strategy_id@version` that supersedes it.
    pub by: String,
    /// Content address of `by`'s registered package: what each link names.
    pub by_package_hash: String,
    /// The instant of the closes: each candidate's `ended_at_ns`.
    pub decided_at_ns: i64,
    /// Candidates closed `SUPERSEDED` now; `0` when none was open.
    pub closed: u64,
    /// What they were before the close, by state and entry state.
    pub closed_groups: Vec<SupersededGroup>,
    /// Of `closed`, those whose scenario had already expired at the instant
    /// (the scan's own rule, `now >= expiry_at_ns`): closed `SUPERSEDED`
    /// here, where the runner's next tick would have closed them
    /// `HORIZON_EXPIRED` with a No-Trade row — stated, not hidden.
    pub past_expiry: u64,
    /// Candidates of `superseded` an earlier run already linked to `by`.
    pub previously_superseded: u64,
    /// Open candidates of a held `superseded` left open: each works toward an order (an entry past
    /// its trigger), or sits on an instrument where the strategy holds an open lot or something
    /// works toward an order. `0` when `superseded` is not held.
    pub kept_open: u64,
}

/// The one JSON line `stockctl packages` prints for an outcome:
/// `{"verb":…,"ok":true,…report fields…}` or [`render_failure`]'s line.
pub fn render<T: Serialize>(
    verb: &str,
    outcome: &Result<T, PackagesError>,
) -> Result<String, serde_json::Error> {
    #[derive(Serialize)]
    struct Success<'a, T> {
        verb: &'a str,
        ok: bool,
        #[serde(flatten)]
        report: &'a T,
    }
    match outcome {
        Ok(report) => serde_json::to_string(&Success {
            verb,
            ok: true,
            report,
        }),
        Err(error) => render_failure(verb, error),
    }
}

/// `{"verb":…,"ok":false,"reason":<code>,"detail":<message>}`.
pub fn render_failure(verb: &str, error: &PackagesError) -> Result<String, serde_json::Error> {
    #[derive(Serialize)]
    struct Failure<'a> {
        verb: &'a str,
        ok: bool,
        reason: &'static str,
        detail: String,
    }
    serde_json::to_string(&Failure {
        verb,
        ok: false,
        reason: error.code(),
        detail: error.to_string(),
    })
}

/// Compiles each source and registers it, all of them or none.
///
/// Every source is read and compiled before the database is touched (a compile
/// refusal takes no lease). Then, under the lease and before the first row is
/// written, every source is planned: its identity is checked against the other
/// sources and the registry, and a source whose package is already registered
/// — the same file again, or one differing only in comments or key order — is
/// recompiled under the creation instant its registered `manifest.json`
/// carries and compared with the registered row field by field, the comparison
/// [`store::register`] makes for a replay. A refusal of any source therefore
/// writes nothing, and a replay is [`Registration::AlreadyRegistered`].
pub fn register(
    state_dir: &Path,
    sources: &[PathBuf],
    clock: &dyn LeaseClock,
    actor: &str,
) -> Result<RegisterReport, PackagesError> {
    if sources.is_empty() {
        return Err(PackagesError::Usage(
            "register needs at least one strategy.toml".to_owned(),
        ));
    }
    let ctx = context(now(clock)?)?;
    let mut batch = Vec::with_capacity(sources.len());
    for path in sources {
        let origin = path.display().to_string();
        let text = read_source(path)?;
        let (package, artifacts) =
            compile_and_lower(&text, &ctx).map_err(|error| PackagesError::CompileRefused {
                origin: origin.clone(),
                error: Box::new(error),
            })?;
        batch.push(Source {
            origin,
            text,
            package,
            artifacts,
        });
    }
    refuse_conflicts_within(&batch)?;

    with_writer(state_dir, clock, |db, at| {
        let mut plans = Vec::with_capacity(batch.len());
        for source in &batch {
            plans.push(reading(db, |conn| plan_registration(conn, source))?);
        }
        let mut packages = Vec::with_capacity(plans.len());
        for (source, planned) in batch.iter().zip(&plans) {
            let (package, artifacts, outcome) = match planned {
                Plan::New => (&source.package, &source.artifacts, Registration::Registered),
                Plan::Replay { package, artifacts } => {
                    (package.as_ref(), artifacts, Registration::AlreadyRegistered)
                }
            };
            let package_hash = store::register(db, package, artifacts, at, actor).map_err(
                |error| match error {
                    RegistryError::Domain(DomainError::DuplicatePackage { package_id }) => {
                        PackagesError::DuplicatePackage {
                            package: source.identity().to_string(),
                            held_by: format!("registered package {package_id}"),
                        }
                    }
                    other => refused(other),
                },
            )?;
            packages.push(RegisteredPackage {
                source: source.origin.clone(),
                strategy: source.identity().to_string(),
                package_hash,
                outcome,
            });
        }
        Ok(RegisterReport {
            compiler_version: COMPILER_VERSION,
            engine_version: ENGINE_VERSION,
            packages,
        })
    })
}

/// Deploys exactly `members` — the full desired set, each package in its own
/// state — if `expected_revision` is still the active revision (`0` = nothing
/// has ever been activated).
///
/// Each named package is read back from the registry and put through
/// [`load_spkg`] under [`context`]; the proof must name the package the row was
/// looked up as. The set then passes the membership gates against the current
/// revision (module docs), and the resulting [`VerifiedPackage`]s go through
/// [`DeploymentSetDraft::insert`] — dependency and policy pins, ABI window,
/// execution semantics, feature contract, and `RETIRED` against [`OpenLots`] —
/// before [`store::activate`] swaps the pointer. Any refusal leaves the previous
/// set active.
pub fn activate(
    state_dir: &Path,
    members: &[Member],
    expected_revision: u64,
    clock: &dyn LeaseClock,
    actor: &str,
) -> Result<ActivateReport, PackagesError> {
    if members.is_empty() {
        return Err(PackagesError::Usage(
            "activate needs at least one <strategy_id>@<version>[=STATE]".to_owned(),
        ));
    }
    // One package per strategy, or an older version held NO_NEW beside an ACTIVE one: the
    // draft decides the pairing (`DeploymentSetDraft::insert`).
    let mut named = BTreeSet::new();
    for member in members {
        if !named.insert(&member.package) {
            return Err(PackagesError::Usage(format!(
                "{} is named twice",
                member.package
            )));
        }
    }
    let previous = planned_against(expected_revision);
    with_writer(state_dir, clock, |db, at| {
        let ctx = context(at)?;
        let current = reading(db, |conn| current_members(conn, expected_revision))?;
        let mut verified = Vec::with_capacity(members.len());
        let mut proposed = Vec::with_capacity(members.len());
        for member in members {
            let (package, record) = verify_registered(db, &member.package, &ctx)?;
            proposed.push(Deployed {
                strategy_id: member.package.strategy_id.clone(),
                version: member.package.version.clone(),
                package_id: record.package_id,
                state: store::runtime_state_code(member.state).to_owned(),
                held: false,
            });
            verified.push((package, member.state));
        }
        reading(db, |conn| membership(conn, &current, &proposed))?;
        let owners = OpenLots::count(db, members.iter().map(|m| m.package.strategy_id.as_str()))?;
        let mut draft = DeploymentSetDraft::new(ctx, &owners);
        for (package, state) in verified {
            draft.insert(package, state).map_err(refused)?;
        }
        let revision =
            store::activate(db, previous, draft, at, actor, ACTIVATE_REASON).map_err(refused)?;
        let (active, readback_error) = settled(revision, deployment(db, revision));
        Ok(ActivateReport {
            previous_revision: previous,
            revision,
            active,
            readback_error,
        })
    })
}

/// Reads the active pointer and its members without claiming anything: a
/// running platform can be listed.
///
/// The pointer is the only mutable row read. A revision and the packages it
/// names never change once written, so the members read after the pointer are
/// the members of the revision it named, even if an activation lands between
/// the two reads.
pub fn list(state_dir: &Path) -> Result<ListReport, PackagesError> {
    let conn = inspect(&existing_database(state_dir)?)?;
    let Some(revision) = registry::active_revision(&conn).map_err(PackagesError::Storage)? else {
        return Ok(ListReport { active: None });
    };
    let members = deployed(&conn, revision).map_err(|error| pointed(error, revision))?;
    Ok(ListReport {
        active: Some(view(revision, &members)),
    })
}

/// Reads, without claiming anything, what stands between the active set and
/// `target` for its strategy and the handover's next steps (module doc,
/// "Handing a strategy to a new version"). A running platform can be read.
pub fn handover(state_dir: &Path, target: &PackageRef) -> Result<HandoverReport, PackagesError> {
    let conn = inspect(&existing_database(state_dir)?)?;
    let registered = registered_id(&conn, target)
        .map_err(PackagesError::Storage)?
        .is_some();
    let active = registry::active_revision(&conn).map_err(PackagesError::Storage)?;
    let members = match active {
        Some(revision) => deployed(&conn, revision).map_err(|error| pointed(error, revision))?,
        None => Vec::new(),
    };
    let current = members
        .iter()
        .find(|member| member.strategy_id == target.strategy_id && !member.held);
    let open_candidates = {
        let mut statement = conn.prepare(OPEN_CANDIDATE_GROUPS).map_err(storage)?;
        let rows = statement
            .query_map(params![target.strategy_id], |row| {
                Ok(OpenCandidateGroup {
                    version: row.get(0)?,
                    state: row.get(1)?,
                    entry_state: row.get(2)?,
                    count: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                    oldest_created_at_ns: row.get(4)?,
                })
            })
            .map_err(storage)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(storage)?
    };
    let open_lots = count(&conn, OPEN_LOTS, &target.strategy_id)?;
    let candidates: u64 = open_candidates.iter().map(|group| group.count).sum();
    let lots = lots_by_package(&conn, &target.strategy_id)?;
    let held: Vec<HeldVersion> = members
        .iter()
        .filter(|member| member.strategy_id == target.strategy_id && member.held)
        .map(|member| HeldVersion {
            strategy: format!("{}@{}", member.strategy_id, member.version),
            package_hash: member.package_id.clone(),
            open_lots: lots
                .get(&Some(member.package_id.clone()))
                .copied()
                .unwrap_or(0),
            open_candidates: open_candidates
                .iter()
                .filter(|group| group.version == member.version)
                .map(|group| group.count)
                .sum(),
        })
        .collect();
    let others: Vec<String> = members
        .iter()
        .filter(|member| member.strategy_id != target.strategy_id)
        .map(|member| format!("{}@{}={}", member.strategy_id, member.version, member.state))
        .collect();
    // The target's own held versions stay in a proposed set while they still own something.
    // What the member's own version owns: the strategy's open lots and candidates less the
    // held versions' (a lot whose pin names no package counts as the member's).
    let own_lots = open_lots.saturating_sub(held.iter().map(|version| version.open_lots).sum());
    let own_candidates =
        candidates.saturating_sub(held.iter().map(|version| version.open_candidates).sum());
    let keep: Vec<String> = held
        .iter()
        .filter(|version| {
            version.strategy != target.to_string()
                && (version.open_lots != 0 || version.open_candidates != 0)
        })
        .map(|version| format!("{}=NO_NEW", version.strategy))
        .collect();
    let set = |tokens: Vec<String>| {
        let mut all = tokens;
        all.extend(keep.iter().cloned());
        all.extend(others.iter().cloned());
        all.join(" ")
    };
    let revision = active.unwrap_or(0);
    let mut blocked_by = Vec::new();
    let mut steps = Vec::new();
    let mut alternatives = Vec::new();
    if !registered {
        blocked_by.push(format!("TARGET_NOT_REGISTERED: {target} is not registered"));
        steps.push(format!(
            "stockctl packages register <state-dir> <the {target} strategy.toml>"
        ));
    }
    match current {
        Some(member) if member.version == target.version => {
            blocked_by.push(format!(
                "ALREADY_DEPLOYED: {target} is {} in revision {revision}",
                member.state
            ));
        }
        Some(member) if own_candidates > 0 || own_lots > 0 => {
            blocked_by.push(format!(
                "OPEN_OWNERS: {}@{} still owns {own_candidates} open candidate(s) and {own_lots} \
                 open lot(s) — {target} alone would leave them without their package",
                member.strategy_id, member.version
            ));
            steps.push(format!(
                "stockctl packages activate <state-dir> {} --expected-revision {revision}  (the old \
                 version held NO_NEW beside the new one: what it owns keeps its rules and it \
                 discovers nothing; {target} takes the new entries)",
                set(vec![
                    format!("{}@{}=NO_NEW", member.strategy_id, member.version),
                    target.to_string(),
                ])
            ));
            let kept: BTreeSet<&str> = held
                .iter()
                .filter_map(|version| version.strategy.split_once('@').map(|(_, v)| v))
                .collect();
            if own_lots == 0
                && open_candidates.iter().all(|group| {
                    group.version == member.version || kept.contains(group.version.as_str())
                })
            {
                alternatives.push(format!(
                    "stockctl packages supersede <state-dir> {}@{} --by {}, then stockctl \
                     packages activate <state-dir> {} --expected-revision {revision}  (no lot is \
                     open: the {own_candidates} open candidate(s) close SUPERSEDED, linked to \
                     {target}, which discovers its own; refused while one has an entry past its \
                     trigger or the runtime holds a working order)",
                    member.strategy_id,
                    member.version,
                    target.version,
                    set(vec![target.to_string()])
                ));
            }
        }
        _ => {
            steps.push(format!(
                "stockctl packages activate <state-dir> {} --expected-revision {revision}",
                set(vec![target.to_string()])
            ));
        }
    }
    Ok(HandoverReport {
        target: target.to_string(),
        target_registered: registered,
        active_revision: active,
        current: current.map(|member| MemberView {
            strategy: format!("{}@{}", member.strategy_id, member.version),
            state: member.state.clone(),
            package_hash: member.package_id.clone(),
            held: false,
        }),
        held,
        open_candidates,
        open_lots,
        blocked_by,
        steps,
        alternatives,
        owner_decisions: vec![
            "NOT_READY: an open candidate carried over to the new pin with its thesis kept \
             (re-pinned after its thesis, expiry and reservations are checked — plan/S8.md) — \
             the old version held NO_NEW keeps its candidates on its own pin until they expire, \
             or `supersede` closes them SUPERSEDED, and the new version discovers its own"
                .to_owned(),
        ],
    })
}

/// Re-activates `to_revision`'s membership as a new revision, if
/// `expected_revision` is still active (`0` = nothing has ever been activated).
///
/// The target passes the membership gates against the current revision exactly
/// as an [`activate`] of it would, and then [`store::rollback_to`] re-verifies
/// every member under [`context`] and re-enters it through the same draft gates
/// a fresh activation passes, `RETIRED` included, before the pointer moves. No
/// package row and no position pin is rewritten.
pub fn rollback(
    state_dir: &Path,
    to_revision: u64,
    expected_revision: u64,
    clock: &dyn LeaseClock,
    actor: &str,
) -> Result<RollbackReport, PackagesError> {
    let unknown = || PackagesError::UnknownRevision {
        revision: to_revision.to_string(),
    };
    // Revisions are SQLite integers: a number past i64 names no revision.
    if i64::try_from(to_revision).is_err() {
        return Err(unknown());
    }
    let previous = planned_against(expected_revision);
    with_writer(state_dir, clock, |db, at| {
        let ctx = context(at)?;
        let current = reading(db, |conn| current_members(conn, expected_revision))?;
        let target = reading(db, |conn| deployed(conn, to_revision))?;
        reading(db, |conn| membership(conn, &current, &target))?;
        let owners = OpenLots::count(db, target.iter().map(|m| m.strategy_id.as_str()))?;
        let revision = store::rollback_to(db, previous, to_revision, ctx, &owners, at, actor)
            .map_err(|error| match error {
                RegistryError::Domain(DomainError::InvalidField { ref field, .. })
                    if field == "deployment_set.revision" =>
                {
                    unknown()
                }
                other => refused(other),
            })?;
        let (active, readback_error) = settled(revision, deployment(db, revision));
        Ok(RollbackReport {
            previous_revision: previous,
            target_revision: to_revision,
            revision,
            active,
            readback_error,
        })
    })
}

/// Closes every open candidate of `superseded` (`strategy_id@version`)
/// `SUPERSEDED` by `by_version` of the same strategy, and links each to
/// `by_version`'s registered package with `actor` and the instant (module
/// doc, "Handing a strategy to a new version").
///
/// Refused, with nothing written, unless:
///
/// * `by_version` is another version, registered, and its stored artifact
///   still verifies under [`context`] — the package the links name is one an
///   activation would load;
/// * `superseded` is registered and the active set deploys the strategy at it,
///   or at `by_version` already ([`PackagesError::NotCurrent`]);
/// * `superseded` owns no open lot ([`PackagesError::OpenLots`]) — a lot pinned
///   to its package, or one whose pin names none while it is the member (the
///   hold path's attribution, [`handover`]); a version held `NO_NEW` beside the
///   member keeps its own lots and refuses nothing (install 20261028f step o:
///   S06 1.6.0 owned no lot, the held 1.5.0 did) — unless the set deploys the
///   strategy at `by_version` and holds `superseded` `NO_NEW` beside it, for its
///   lots (below);
/// * nothing works toward an order ([`PackagesError::WorkingOrders`]): no open
///   candidate of the strategy, of any version, has an entry past its trigger
///   (`ORDER_PENDING`, `ACTIVE`, or `TRIGGERED` under a registered order
///   intent — one no intent carries goes back to `WATCH` at the runner's
///   boot), and the runtime holds none of
///   the pending work its shutdown plan drains before it releases the lease —
///   an order not final, a pending buy, a live capital reservation, an
///   unacknowledged execution frame. Orders and pending buys name no
///   strategy, so any of them refuses;
/// * every candidate row restores ([`CandidateRegistry::restore`], as the
///   runner restores them) and the kernel accepts each close at the
///   command's instant ([`PackagesError::Lifecycle`]).
///
/// Each close is [`CandidateRegistry::close`]'s transition and nothing else
/// (checked before it is written), stored with the durable tick's own
/// optimistic `UPDATE`; the links follow in the same transaction. A closed
/// candidate is final, so a second run finds nothing open and writes nothing.
/// A candidate whose scenario had already expired at the instant closes
/// `SUPERSEDED` all the same, and the report counts it
/// ([`SupersedeReport::past_expiry`]).
///
/// A held `superseded` (owner 2026-10-26: the waiting candidates of an old
/// version held for its lots never enter, and the runner still walks them every
/// tick) keeps its lots, its `NO_NEW` place in the set, and every open
/// candidate that works toward an order or sits where one could touch it: an
/// entry past its trigger (any `TRIGGERED`, `ORDER_PENDING`, `ACTIVE`), or an
/// instrument where the strategy holds an open lot, an order is not final or a
/// buy is pending ([`SupersedeReport::kept_open`]). The rest close as above.
/// Its orders are its lots' own work, so they keep nothing else from closing;
/// an unacknowledged execution frame, or a live reservation no order or pending
/// buy backs, refuses as [`PackagesError::WorkingOrders`].
pub fn supersede(
    state_dir: &Path,
    superseded: &PackageRef,
    by_version: &str,
    clock: &dyn LeaseClock,
    actor: &str,
) -> Result<SupersedeReport, PackagesError> {
    let successor = PackageRef::parse(&format!("{}@{by_version}", superseded.strategy_id))
        .map_err(|_| PackagesError::Usage(format!("--by `{by_version}` is not a version")))?;
    if successor.version == superseded.version {
        return Err(PackagesError::Usage(format!(
            "{superseded} cannot be superseded by itself"
        )));
    }
    with_writer(state_dir, clock, |db, at| {
        let ctx = context(at)?;
        let (_, record) = verify_registered(db, &successor, &ctx)?;
        let plan = reading(db, |conn| {
            plan_supersession(conn, superseded, &successor, at)
        })?;
        if !plan.closes.is_empty() {
            db.write_transaction(|tx| {
                for close in &plan.closes {
                    let after = &close.after;
                    let terminal = after.terminal.as_ref();
                    let changed = tx.execute(
                        CANDIDATE_UPDATE,
                        params![
                            after.id.as_str(),
                            after.state.code(),
                            after.entry.map(|state| state.code()),
                            after.revision,
                            close.next_row_version,
                            terminal.map(|end| end.reason.code()),
                            terminal.map(|end| end.at_ns),
                            close.json,
                            close.row_version
                        ],
                    )?;
                    if changed != 1 {
                        return Err(DomainError::InvalidField {
                            field: "candidate_record.row_version".to_owned(),
                            reason: format!(
                                "{} moved after the supersession read it",
                                after.id.as_str()
                            ),
                        });
                    }
                    tx.execute(
                        SUPERSESSION_INSERT,
                        params![
                            after.id.as_str(),
                            superseded.strategy_id,
                            superseded.version,
                            successor.version,
                            record.package_id,
                            at,
                            actor,
                            SUPERSEDE_REASON
                        ],
                    )?;
                }
                Ok(())
            })
            .map_err(PackagesError::Storage)?;
        }
        Ok(SupersedeReport {
            superseded: superseded.to_string(),
            by: successor.to_string(),
            by_package_hash: record.package_id,
            decided_at_ns: at,
            closed: u64::try_from(plan.closes.len())
                .map_err(|_| PackagesError::Storage(DomainError::NumericOverflow))?,
            closed_groups: plan.groups,
            past_expiry: plan.past_expiry,
            previously_superseded: plan.previously,
            kept_open: plan.kept_open,
        })
    })
}

/// Open lots per strategy, counted from `open_positions` under the writer
/// lease the activation is written under — the production
/// [`OpenPositionCount`].
///
/// Only the strategies the draft names are counted. Any other strategy is an
/// error rather than zero: a strategy nobody counted must not be retirable by
/// omission.
pub struct OpenLots(BTreeMap<String, u64>);

impl OpenLots {
    /// Counts the open lots of each of `strategies`: rows of `open_positions`
    /// the strategy manages whose quantity is not zero, and lots its management
    /// still holds ([`OPEN_LOTS`]).
    ///
    /// # Errors
    ///
    /// [`PackagesError::Storage`] when `open_positions` cannot be read.
    pub fn count<'s>(
        db: &WriterConnection,
        strategies: impl IntoIterator<Item = &'s str>,
    ) -> Result<OpenLots, PackagesError> {
        let wanted: BTreeSet<&str> = strategies.into_iter().collect();
        reading(db, |conn| {
            let mut counts = BTreeMap::new();
            for strategy_id in wanted {
                counts.insert(strategy_id.to_owned(), count(conn, OPEN_LOTS, strategy_id)?);
            }
            Ok(OpenLots(counts))
        })
    }
}

impl OpenPositionCount for OpenLots {
    fn open_positions(&self, strategy_id: &str) -> Result<u64, DomainError> {
        self.0
            .get(strategy_id)
            .copied()
            .ok_or_else(|| DomainError::InvalidField {
                field: "open_positions.management_owner_strategy".to_owned(),
                reason: format!("{strategy_id} was not counted for this activation"),
            })
    }
}

/// One compiled source of a [`register`] command.
struct Source {
    origin: String,
    text: String,
    package: CompiledPackage,
    artifacts: Artifacts,
}

impl Source {
    fn identity(&self) -> PackageRef {
        PackageRef {
            strategy_id: self.package.manifest.strategy_id.clone(),
            version: self.package.manifest.version.clone(),
        }
    }
}

/// What [`register`] will hand [`store::register`] for one source.
enum Plan {
    /// Not registered yet: the source's own compilation.
    New,
    /// Already registered: the recompilation that reproduces the stored row.
    Replay {
        package: Box<CompiledPackage>,
        artifacts: Artifacts,
    },
}

/// One member of a revision — or a version it holds beside one — joined to its registered row.
struct Deployed {
    strategy_id: String,
    version: String,
    package_id: String,
    state: String,
    /// Held `NO_NEW` beside the strategy's member ([`registry::held_of`]).
    held: bool,
}

/// Reads the host clock for this module.
fn now(clock: &dyn LeaseClock) -> Result<i64, PackagesError> {
    clock
        .now_ns()
        .map_err(|error| PackagesError::Clock(error.to_string()))
}

/// Reads a source as UTF-8 text; bytes that are not are the compiler's
/// `SOURCE_NOT_UTF8`, not a lossy conversion.
fn read_source(path: &Path) -> Result<String, PackagesError> {
    let bytes = std::fs::read(path).map_err(|error| PackagesError::SourceUnreadable {
        path: path.display().to_string(),
        error,
    })?;
    String::from_utf8(bytes).map_err(|_| PackagesError::CompileRefused {
        origin: path.display().to_string(),
        error: Box::new(CompileError::SourceNotUtf8),
    })
}

/// Two sources of one command that claim one `strategy_id@version` with
/// different content.
fn refuse_conflicts_within(batch: &[Source]) -> Result<(), PackagesError> {
    for (index, source) in batch.iter().enumerate() {
        let identity = source.identity();
        if let Some(earlier) = batch[..index].iter().find(|earlier| {
            earlier.identity() == identity
                && earlier.package.package_hash != source.package.package_hash
        }) {
            return Err(PackagesError::DuplicatePackage {
                package: identity.to_string(),
                held_by: format!(
                    "{} in the same command (package {})",
                    earlier.origin, earlier.package.package_hash
                ),
            });
        }
    }
    Ok(())
}

/// Decides, without writing, what registering `source` will do.
fn plan_registration(conn: &Connection, source: &Source) -> Result<Plan, PackagesError> {
    let identity = source.identity();
    let Some(row) = registry::package_record(conn, &source.package.package_hash)
        .map_err(PackagesError::Storage)?
    else {
        if let Some(held) = registered_id(conn, &identity).map_err(PackagesError::Storage)? {
            return Err(PackagesError::DuplicatePackage {
                package: identity.to_string(),
                held_by: format!("registered package {held}"),
            });
        }
        return Ok(Plan::New);
    };
    // `manifest.json` records the instant it was compiled at, so the replay is
    // compiled at that instant. The same package then reproduces the stored
    // row byte for byte; anything else is a row this build does not reproduce
    // under that content address.
    let replay = context(manifest_created_at(&row)?)?;
    let (package, artifacts) = compile_and_lower(&source.text, &replay).map_err(|error| {
        PackagesError::CompileRefused {
            origin: source.origin.clone(),
            error: Box::new(error),
        }
    })?;
    let ir_hash = decode_spkg(&artifacts.spkg_pb)
        .map_err(|error| PackagesError::CompileRefused {
            origin: source.origin.clone(),
            error: Box::new(error),
        })?
        .ir_hash;
    for (field, stored, reproduced) in [
        (
            "strategy_id",
            &row.strategy_id,
            &package.manifest.strategy_id,
        ),
        ("version", &row.version, &package.manifest.version),
        ("package_hash", &row.package_hash, &package.package_hash),
        ("fingerprint", &row.fingerprint, &package.fingerprint),
        ("ir_hash", &row.ir_hash, &ir_hash),
        (
            "manifest_json",
            &row.manifest_json,
            &artifacts.manifest_json,
        ),
    ] {
        if stored != reproduced {
            return Err(PackagesError::Corrupt {
                reason: format!(
                    "registered package {} does not reproduce from {}: its {field} differs",
                    row.package_id, source.origin
                ),
            });
        }
    }
    if row.spkg_pb != artifacts.spkg_pb {
        return Err(PackagesError::Corrupt {
            reason: format!(
                "registered package {} does not reproduce from {}: its spkg_pb differs",
                row.package_id, source.origin
            ),
        });
    }
    Ok(Plan::Replay {
        package: Box::new(package),
        artifacts,
    })
}

/// `created_at_ns` of a registered `manifest.json`.
fn manifest_created_at(row: &PackageRecordRow) -> Result<i64, PackagesError> {
    let corrupt = |why: String| PackagesError::Corrupt {
        reason: format!("registered package {}: {why}", row.package_id),
    };
    let manifest: Value = serde_json::from_str(&row.manifest_json)
        .map_err(|error| corrupt(format!("manifest.json does not parse: {error}")))?;
    manifest
        .get("created_at_ns")
        .and_then(Value::as_i64)
        .ok_or_else(|| corrupt("manifest.json has no integer created_at_ns".to_owned()))
}

/// The registered package named `wanted`, proved from its stored bytes, and
/// its row.
fn verify_registered(
    db: &WriterConnection,
    wanted: &PackageRef,
    ctx: &CompileContext<'_>,
) -> Result<(VerifiedPackage, PackageRecordRow), PackagesError> {
    let record = reading(db, |conn| {
        match registered_id(conn, wanted).map_err(PackagesError::Storage)? {
            Some(package_id) => {
                registry::package_record(conn, &package_id).map_err(PackagesError::Storage)
            }
            None => Ok(None),
        }
    })?
    .ok_or_else(|| PackagesError::NotRegistered {
        package: wanted.to_string(),
    })?;
    let verified = load_spkg(&record.spkg_pb, ctx).map_err(|error| PackagesError::NotReady {
        strategy_id: wanted.strategy_id.clone(),
        reason: format!(
            "registered package {} no longer verifies against its source under this build: {}",
            record.package_id,
            error.code()
        ),
    })?;
    // `load_spkg` proves the bytes are some honest package's projection, not
    // that they are the package the row was looked up as. A row naming one
    // package and holding another would otherwise deploy the other one.
    let proved = &verified.compiled.manifest;
    if proved.strategy_id != wanted.strategy_id
        || proved.version != wanted.version
        || verified.compiled.package_hash != record.package_id
    {
        return Err(PackagesError::Corrupt {
            reason: format!(
                "the row registered as {wanted} (package {}) holds an artifact that proves \
                 {}@{} (package {})",
                record.package_id,
                proved.strategy_id,
                proved.version,
                verified.compiled.package_hash
            ),
        });
    }
    Ok((verified, record))
}

/// The package id registered under `identity`: `package_record` holds at most
/// one per `(strategy_id, version)` (`UNIQUE`).
fn registered_id(conn: &Connection, identity: &PackageRef) -> Result<Option<String>, DomainError> {
    Ok(conn
        .query_row(
            "SELECT package_id FROM package_record WHERE strategy_id = ?1 AND version = ?2",
            params![identity.strategy_id, identity.version],
            |row| row.get(0),
        )
        .optional()?)
}

/// `expected_revision` as the store takes it: `0` is "nothing activated yet".
fn planned_against(expected_revision: u64) -> Option<u64> {
    (expected_revision != 0).then_some(expected_revision)
}

/// The members of the active revision, after checking it is the one the
/// command planned against.
///
/// The compare-and-swap checks the expectation again; checking it first means
/// a stale plan is reported as stale rather than as whatever the gates would
/// have said about a set it was not planned against.
fn current_members(
    conn: &Connection,
    expected_revision: u64,
) -> Result<Vec<Deployed>, PackagesError> {
    let actual = registry::active_revision(conn).map_err(PackagesError::Storage)?;
    if actual.unwrap_or(0) != expected_revision {
        return Err(PackagesError::StaleRevision {
            expected: expected_revision,
            actual: actual.unwrap_or(0),
        });
    }
    match actual {
        None => Ok(Vec::new()),
        Some(revision) => deployed(conn, revision).map_err(|error| pointed(error, revision)),
    }
}

/// The membership gates: what the move from `current` to `proposed` would
/// strand or revive.
fn membership<'a>(
    conn: &Connection,
    current: &'a [Deployed],
    proposed: &'a [Deployed],
) -> Result<(), PackagesError> {
    let retired = store::runtime_state_code(RuntimeState::Retired);
    for member in proposed.iter().filter(|member| member.state != retired) {
        let first: Option<i64> = conn
            .query_row(
                "SELECT min(revision) FROM deployment_member
                  WHERE package_id = ?1 AND runtime_state = ?2",
                params![member.package_id, retired],
                |row| row.get(0),
            )
            .map_err(storage)?;
        if let Some(revision) = first {
            return Err(PackagesError::RetiredTerminal {
                package: format!("{}@{}", member.strategy_id, member.version),
                state: member.state.clone(),
                retired_in: u64::try_from(revision)
                    .map_err(|_| PackagesError::Storage(DomainError::NumericOverflow))?,
            });
        }
    }
    // A strategy whose loaded packages change keeps every open lot and candidate on a package
    // the proposed set still loads — its member or a version it holds beside it (FIX-1025
    // C6(c)); a lot whose pin names no package (or one the set no longer loads) is stranded.
    let strategies: BTreeSet<&str> = current.iter().map(|m| m.strategy_id.as_str()).collect();
    for strategy_id in strategies {
        let loaded = |set: &[Deployed]| -> BTreeSet<String> {
            set.iter()
                .filter(|member| member.strategy_id == strategy_id)
                .map(|member| member.package_id.clone())
                .collect()
        };
        let (before, after) = (loaded(current), loaded(proposed));
        if before == after {
            continue;
        }
        // The version new work uses: a proposed set names the held one too, unmarked, so the
        // `ACTIVE` one of two is the member.
        let active = store::runtime_state_code(RuntimeState::Active);
        let member_of = |set: &'a [Deployed]| {
            set.iter()
                .filter(|member| member.strategy_id == strategy_id && !member.held)
                .max_by_key(|member| member.state == active)
        };
        let change = match (member_of(current), member_of(proposed)) {
            (_, None) => "is dropped by the proposed set".to_owned(),
            (Some(held), Some(member)) if member.package_id != held.package_id => format!(
                "is re-versioned by the proposed set from {} to {}",
                held.version, member.version
            ),
            _ => "loses a version it held by the proposed set".to_owned(),
        };
        let versions: BTreeSet<&str> = proposed
            .iter()
            .filter(|member| member.strategy_id == strategy_id)
            .map(|member| member.version.as_str())
            .collect();
        let open_lots: u64 = lots_by_package(conn, strategy_id)?
            .into_iter()
            .filter(|(hash, _)| hash.as_ref().is_none_or(|hash| !after.contains(hash)))
            .map(|(_, lots)| lots)
            .sum();
        let open_candidates: u64 = candidates_by_version(conn, strategy_id)?
            .into_iter()
            .filter(|(version, _)| !versions.contains(version.as_str()))
            .map(|(_, open)| open)
            .sum();
        if open_lots != 0 || open_candidates != 0 {
            return Err(PackagesError::OpenOwners {
                strategy_id: strategy_id.to_owned(),
                change,
                open_lots,
                open_candidates,
            });
        }
    }
    Ok(())
}

/// A strategy's open lots ([`OPEN_LOTS`]) by the package their pin names: `None` for a lot
/// whose pin names none, or whose two rows name two (it belongs to no package for certain).
fn lots_by_package(
    conn: &Connection,
    strategy_id: &str,
) -> Result<BTreeMap<Option<String>, u64>, PackagesError> {
    let mut statement = conn.prepare(OPEN_LOT_PINS).map_err(storage)?;
    let rows = statement
        .query_map(params![strategy_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .map_err(storage)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(storage)?;
    let mut pins: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (position_id, hash) in rows {
        match pins.entry(position_id) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(hash);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                if *slot.get() != hash {
                    slot.insert(None);
                }
            }
        }
    }
    let mut lots = BTreeMap::new();
    for pin in pins.into_values() {
        *lots.entry(pin).or_insert(0_u64) += 1;
    }
    Ok(lots)
}

/// A strategy's open candidates ([`OPEN_CANDIDATE_VERSIONS`]) by the version they are pinned to.
fn candidates_by_version(
    conn: &Connection,
    strategy_id: &str,
) -> Result<BTreeMap<String, u64>, PackagesError> {
    let mut statement = conn.prepare(OPEN_CANDIDATE_VERSIONS).map_err(storage)?;
    let rows = statement
        .query_map(params![strategy_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(storage)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(storage)?;
    rows.into_iter()
        .map(|(version, open)| {
            u64::try_from(open)
                .map(|open| (version, open))
                .map_err(|_| PackagesError::Storage(DomainError::NumericOverflow))
        })
        .collect()
}

/// One `count(*)` of `sql` for `strategy_id`.
fn count(conn: &Connection, sql: &str, strategy_id: &str) -> Result<u64, PackagesError> {
    let counted: i64 = conn
        .query_row(sql, params![strategy_id], |row| row.get(0))
        .map_err(storage)?;
    u64::try_from(counted).map_err(|_| PackagesError::Storage(DomainError::NumericOverflow))
}

/// One `count(*)` of `sql`, which takes no parameter.
/// Every order intent the runtime registered (`execution_intents`), whatever its account.
fn registered_intents(conn: &Connection) -> Result<BTreeSet<String>, PackagesError> {
    let mut stmt = conn
        .prepare("SELECT intent_id FROM execution_intents")
        .map_err(storage)?;
    stmt.query_map([], |row| row.get::<_, String>(0))
        .map_err(storage)?
        .collect::<Result<_, _>>()
        .map_err(storage)
}

fn count_all(conn: &Connection, sql: &str) -> Result<u64, PackagesError> {
    let counted: i64 = conn.query_row(sql, [], |row| row.get(0)).map_err(storage)?;
    u64::try_from(counted).map_err(|_| PackagesError::Storage(DomainError::NumericOverflow))
}

/// One candidate [`supersede`] closes: the row version it was read at and is
/// written at, and the record the kernel made of it.
struct Superseding {
    row_version: i64,
    next_row_version: i64,
    after: CandidateRecordWire,
    json: String,
}

/// What [`supersede`] writes, decided under the lease before the write.
struct Supersession {
    closes: Vec<Superseding>,
    groups: Vec<SupersededGroup>,
    past_expiry: u64,
    previously: u64,
    kept_open: u64,
}

/// One column of strings `sql` answers, bound to `strategy_id` when it takes a parameter.
fn strings(
    conn: &Connection,
    sql: &str,
    strategy_id: Option<&str>,
) -> Result<BTreeSet<String>, PackagesError> {
    let mut stmt = conn.prepare(sql).map_err(storage)?;
    let first = |row: &rusqlite::Row<'_>| row.get::<_, String>(0);
    let rows = match strategy_id {
        Some(id) => stmt.query_map(params![id], first),
        None => stmt.query_map([], first),
    }
    .map_err(storage)?;
    rows.collect::<Result<_, _>>().map_err(storage)
}

/// The gates of [`supersede`], in its documented order, and the closes they
/// admit.
fn plan_supersession(
    conn: &Connection,
    superseded: &PackageRef,
    successor: &PackageRef,
    at: i64,
) -> Result<Supersession, PackagesError> {
    let strategy_id = superseded.strategy_id.as_str();
    if registered_id(conn, superseded)
        .map_err(PackagesError::Storage)?
        .is_none()
    {
        return Err(PackagesError::NotRegistered {
            package: superseded.to_string(),
        });
    }
    let active = registry::active_revision(conn).map_err(PackagesError::Storage)?;
    let set = match active {
        Some(revision) => deployed(conn, revision).map_err(|error| pointed(error, revision))?,
        None => Vec::new(),
    };
    let current = set.iter().find(|member| member.strategy_id == strategy_id);
    // `superseded` held NO_NEW beside the member at `successor` (`package-set.ps1`, a re-versioned
    // strategy with open lots): its lots keep its rules, and only its waiting candidates close.
    let held = current.is_some_and(|member| !member.held && member.version == successor.version)
        && set.iter().any(|member| {
            member.held && member.strategy_id == strategy_id && member.version == superseded.version
        });
    match current {
        Some(member)
            if member.version == superseded.version || member.version == successor.version => {}
        Some(member) => {
            return Err(PackagesError::NotCurrent {
                package: superseded.to_string(),
                current: format!(
                    "revision {} deploys {}@{}={}",
                    active.unwrap_or(0),
                    member.strategy_id,
                    member.version,
                    member.state
                ),
            });
        }
        None => {
            return Err(PackagesError::NotCurrent {
                package: superseded.to_string(),
                current: format!("no active revision deploys {strategy_id}"),
            });
        }
    }
    if !held {
        // `superseded`'s own lots (install 20261028f step o): those its pin names, and — while it
        // is the member — those whose pin names no package, as `handover` counts the member's. A
        // version held NO_NEW beside it keeps its own.
        let package = registered_id(conn, superseded)
            .map_err(PackagesError::Storage)?
            .ok_or_else(|| PackagesError::NotRegistered {
                package: superseded.to_string(),
            })?;
        let member = current.is_some_and(|member| member.version == superseded.version);
        let lots = lots_by_package(conn, strategy_id)?;
        let open_lots = lots.get(&Some(package)).copied().unwrap_or(0)
            + if member {
                lots.get(&None).copied().unwrap_or(0)
            } else {
                0
            };
        if open_lots != 0 {
            return Err(PackagesError::OpenLots {
                strategy_id: strategy_id.to_owned(),
                count: open_lots,
            });
        }
    }
    let (mut candidates, mut rows) = restored(conn)?;
    let intents = registered_intents(conn)?;
    // The superseded version's own entries past their trigger (install 20261029a step o, 06:39:
    // an older version held NO_NEW keeps working its lot's candidate, which never refuses the
    // member's re-versioning — the held path's `kept` reads the same version).
    let in_flight: Vec<&str> = candidates
        .iter()
        .filter(|record| {
            record.is_open()
                && record.id().strategy_id() == strategy_id
                && record.id().strategy_version() == superseded.version
                && match record.entry() {
                    // A trigger no order intent carries works toward nothing: the runner's boot
                    // sends it back to `WATCH` (`ScanRuntime::release_unplanned`, row `r1`).
                    Some(EntryState::Triggered) => {
                        let decided = record
                            .last_step_at_ns()
                            .unwrap_or(record.created().decision_at_ns());
                        intents.contains(&crate::composition::plan::entry_intent_id(
                            record.id(),
                            decided,
                        ))
                    }
                    Some(EntryState::OrderPending | EntryState::Active) => true,
                    _ => false,
                }
        })
        .map(|record| record.id().as_str())
        .collect();
    let frames = count_all(conn, UNACKED_FRAMES)?;
    let mut kept: BTreeSet<String> = BTreeSet::new();
    if held {
        // The held version keeps working its lots — an exit, a ladder leg — so orders are no
        // reason to refuse; what they touch stays open instead. A frame the peer has not
        // acknowledged, or money reserved toward an order no row names, is read as the
        // supersession of a member is: refused.
        let unbacked = count_all(conn, UNBACKED_RESERVATIONS)?;
        if frames != 0 || unbacked != 0 {
            return Err(PackagesError::WorkingOrders {
                strategy_id: strategy_id.to_owned(),
                detail: format!(
                    "the runtime holds {frames} unacknowledged execution frame(s) and {unbacked} \
                     live capital reservation(s) no order or pending buy backs"
                ),
            });
        }
        let working = strings(conn, WORKING_INSTRUMENTS, None)?;
        let lots = strings(conn, OPEN_LOT_INSTRUMENTS, Some(strategy_id))?;
        kept = candidates
            .iter()
            .filter(|record| {
                record.is_open()
                    && record.id().strategy_id() == strategy_id
                    && record.id().strategy_version() == superseded.version
                    && (matches!(
                        record.entry(),
                        Some(EntryState::Triggered | EntryState::OrderPending | EntryState::Active)
                    ) || working.contains(record.id().instrument_id())
                        || lots.contains(record.id().instrument_id()))
            })
            .map(|record| record.id().as_str().to_owned())
            .collect();
    } else {
        let orders = count_all(conn, PENDING_ORDERS)?;
        let reservations = count_all(conn, LIVE_RESERVATIONS)?;
        if !in_flight.is_empty() || orders != 0 || reservations != 0 || frames != 0 {
            return Err(PackagesError::WorkingOrders {
                strategy_id: strategy_id.to_owned(),
                detail: format!(
                    "{} of them have an entry past its trigger{}, and the runtime holds {orders} \
                     pending order(s) or buy(s), {reservations} live capital reservation(s) and \
                     {frames} unacknowledged execution frame(s)",
                    in_flight.len(),
                    in_flight
                        .first()
                        .map_or_else(String::new, |id| format!(" ({id} first)")),
                ),
            });
        }
    }
    let targets: Vec<CandidateId> = candidates
        .iter()
        .filter(|record| {
            record.is_open()
                && record.id().strategy_id() == strategy_id
                && record.id().strategy_version() == superseded.version
                && !kept.contains(record.id().as_str())
        })
        .map(|record| record.id().clone())
        .collect();
    let mut groups: BTreeMap<(&'static str, &'static str), u64> = BTreeMap::new();
    let mut past_expiry = 0_u64;
    for record in targets.iter().filter_map(|id| candidates.get(id)) {
        let key = (
            record.state().code(),
            record.entry().map_or("", |entry| entry.code()),
        );
        *groups.entry(key).or_default() += 1;
        if record
            .scenario()
            .is_some_and(|scenario| at >= scenario.coordinates().expiry_at_ns())
        {
            past_expiry += 1;
        }
    }
    for id in &targets {
        candidates
            .close(id, CandidateTerminalReason::Superseded, at)
            .map_err(|error| PackagesError::Lifecycle(Box::new(error)))?;
    }
    let mut after: BTreeMap<String, CandidateRecordWire> = candidates
        .records()
        .into_iter()
        .map(|wire| (wire.id.as_str().to_owned(), wire))
        .collect();
    let mut closes = Vec::with_capacity(targets.len());
    for id in &targets {
        let defect = |what: String| PackagesError::Corrupt {
            reason: format!("{}: {what}", id.as_str()),
        };
        let (row_version, before) = rows
            .remove(id.as_str())
            .ok_or_else(|| defect("the restored candidate has no row".to_owned()))?;
        let closed = after
            .remove(id.as_str())
            .ok_or_else(|| defect("the closed candidate left the registry".to_owned()))?;
        if !closes_only(&before, &closed, at) {
            return Err(defect(
                "the lifecycle kernel's close is not the move a supersession writes".to_owned(),
            ));
        }
        let next_row_version = row_version
            .checked_add(1)
            .ok_or(PackagesError::Storage(DomainError::NumericOverflow))?;
        let json = serde_json::to_string(&closed)
            .map_err(|error| defect(format!("its record does not encode: {error}")))?;
        closes.push(Superseding {
            row_version,
            next_row_version,
            after: closed,
            json,
        });
    }
    let previously: i64 = conn
        .query_row(
            SUPERSEDED_BEFORE,
            params![strategy_id, superseded.version, successor.version],
            |row| row.get(0),
        )
        .map_err(storage)?;
    Ok(Supersession {
        closes,
        groups: groups
            .into_iter()
            .map(|((state, entry_state), count)| SupersededGroup {
                state: state.to_owned(),
                entry_state: entry_state.to_owned(),
                count,
            })
            .collect(),
        past_expiry,
        previously: u64::try_from(previously)
            .map_err(|_| PackagesError::Storage(DomainError::NumericOverflow))?,
        kept_open: u64::try_from(kept.len())
            .map_err(|_| PackagesError::Storage(DomainError::NumericOverflow))?,
    })
}

/// Each candidate row's version and record, by candidate id.
type StoredCandidates = BTreeMap<String, (i64, CandidateRecordWire)>;

/// Every candidate row, restored as the runner restores them, and each row's
/// version and record.
fn restored(conn: &Connection) -> Result<(CandidateRegistry, StoredCandidates), PackagesError> {
    let mut statement = conn.prepare(CANDIDATE_ROWS).map_err(storage)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(storage)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(storage)?;
    let mut stored = BTreeMap::new();
    let mut wires = Vec::with_capacity(rows.len());
    for (json, row_version) in rows {
        let wire: CandidateRecordWire =
            serde_json::from_str(&json).map_err(|error| PackagesError::Corrupt {
                reason: format!("a candidate_record document does not decode: {error}"),
            })?;
        stored.insert(wire.id.as_str().to_owned(), (row_version, wire.clone()));
        wires.push(wire);
    }
    let registry = CandidateRegistry::restore(wires).map_err(|error| PackagesError::Corrupt {
        reason: format!(
            "candidate_record is not a snapshot the lifecycle kernel restores ({}): {error}",
            error.code()
        ),
    })?;
    Ok((registry, stored))
}

/// Whether `after` is `before` closed `SUPERSEDED` at `at` and nothing else:
/// one more revision and the terminal pair, every other field as it was —
/// the durable tick's history rule, and more.
fn closes_only(before: &CandidateRecordWire, after: &CandidateRecordWire, at: i64) -> bool {
    before.revision.checked_add(1).is_some_and(|revision| {
        *after
            == CandidateRecordWire {
                state: CandidateState::Closed,
                revision,
                terminal: Some(CandidateTerminalWire {
                    reason: CandidateTerminalReason::Superseded,
                    at_ns: at,
                }),
                ..before.clone()
            }
    })
}

/// A store refusal as the operator's reason.
fn refused(error: RegistryError) -> PackagesError {
    match error {
        RegistryError::Domain(DomainError::StaleRevision { expected, actual }) => {
            PackagesError::StaleRevision { expected, actual }
        }
        RegistryError::Domain(error) => PackagesError::Storage(error),
        RegistryError::Compile(error) => PackagesError::CompileRefused {
            origin: "a registered package".to_owned(),
            error: Box::new(error),
        },
        RegistryError::NotReady {
            strategy_id,
            reason,
        } => PackagesError::NotReady {
            strategy_id,
            reason,
        },
        RegistryError::RetireWithOpenPositions { strategy_id, count } => {
            PackagesError::RetireWithOpenPositions { strategy_id, count }
        }
        RegistryError::Corrupt { reason } => PackagesError::Corrupt { reason },
    }
}

/// The members of `revision`, then the versions it holds beside them, each joined to its
/// registered row.
///
/// A revision that was never activated is [`PackagesError::UnknownRevision`];
/// a member whose package is not registered, or is registered for another
/// strategy, is the ledger contradicting itself.
fn deployed(conn: &Connection, revision: u64) -> Result<Vec<Deployed>, PackagesError> {
    let members = registry::members_of(conn, revision).map_err(|error| match error {
        DomainError::InvalidField { ref field, .. } if field == "deployment_set.revision" => {
            PackagesError::UnknownRevision {
                revision: revision.to_string(),
            }
        }
        other => PackagesError::Storage(other),
    })?;
    members
        .into_iter()
        .map(|member| -> Result<Deployed, PackagesError> {
            let record = registry::package_record(conn, &member.package_id)
                .map_err(PackagesError::Storage)?
                .filter(|record| record.strategy_id == member.strategy_id)
                .ok_or_else(|| PackagesError::Corrupt {
                    reason: format!(
                        "revision {revision} deploys package {} for {}, and no package of that \
                         strategy is registered under that id",
                        member.package_id, member.strategy_id
                    ),
                })?;
            Ok(Deployed {
                strategy_id: member.strategy_id,
                version: record.version,
                package_id: member.package_id,
                state: member.runtime_state,
                held: false,
            })
        })
        .chain(
            registry::held_of(conn, revision)
                .map_err(PackagesError::Storage)?
                .into_iter()
                .map(|row| -> Result<Deployed, PackagesError> {
                    let record = registry::package_record(conn, &row.package_id)
                        .map_err(PackagesError::Storage)?
                        .filter(|record| record.strategy_id == row.strategy_id)
                        .ok_or_else(|| PackagesError::Corrupt {
                            reason: format!(
                                "revision {revision} holds package {} for {}, and no package of \
                                 that strategy is registered under that id",
                                row.package_id, row.strategy_id
                            ),
                        })?;
                    Ok(Deployed {
                        strategy_id: row.strategy_id,
                        version: record.version,
                        package_id: row.package_id,
                        state: store::runtime_state_code(RuntimeState::NoNew).to_owned(),
                        held: true,
                    })
                }),
        )
        .collect()
}

/// The pointer naming a revision that was never activated is the ledger
/// contradicting itself, as `store::load_active` reports it.
fn pointed(error: PackagesError, revision: u64) -> PackagesError {
    match error {
        PackagesError::UnknownRevision { .. } => PackagesError::Corrupt {
            reason: format!(
                "the active pointer names revision {revision}, which was never activated"
            ),
        },
        other => other,
    }
}

/// A revision as printed.
fn view(revision: u64, members: &[Deployed]) -> DeploymentView {
    DeploymentView {
        revision,
        members: members
            .iter()
            .map(|member| MemberView {
                strategy: format!("{}@{}", member.strategy_id, member.version),
                state: member.state.clone(),
                package_hash: member.package_id.clone(),
                held: member.held,
            })
            .collect(),
    }
}

/// The revision just written, read back through the writer.
fn deployment(db: &WriterConnection, revision: u64) -> Result<DeploymentView, PackagesError> {
    let members = reading(db, |conn| deployed(conn, revision))?;
    Ok(view(revision, &members))
}

/// A report's `active` and `readback_error` once the pointer has moved to
/// `revision`: a failed read-back does not undo the swap, so it is reported
/// beside it, not instead of it.
fn settled(
    revision: u64,
    readback: Result<DeploymentView, PackagesError>,
) -> (Option<DeploymentView>, Option<String>) {
    match readback {
        Ok(view) => (Some(view), None),
        Err(error) => (
            None,
            Some(format!(
                "the active pointer moved to revision {revision}, but reading it back failed \
                 ({}): {error}",
                error.code()
            )),
        ),
    }
}

/// Runs `read` on the writer's connection, in this module's error type.
fn reading<T>(
    db: &WriterConnection,
    read: impl FnOnce(&Connection) -> Result<T, PackagesError>,
) -> Result<T, PackagesError> {
    db.read(|conn| Ok(read(conn)))
        .map_err(PackagesError::Storage)?
}

/// `<state-dir>/runtime.sqlite`, which must already exist.
fn existing_database(state_dir: &Path) -> Result<PathBuf, PackagesError> {
    let path = state_dir.join(RUNTIME_DATABASE);
    if path.is_file() {
        return Ok(path);
    }
    Err(PackagesError::RuntimeDbMissing {
        path: path.display().to_string(),
        detail: "does not exist",
    })
}

/// A SQLite failure outside a [`WriterConnection`].
fn storage(error: rusqlite::Error) -> PackagesError {
    PackagesError::Storage(error.into())
}

/// A read-only connection to a `runtime.sqlite` of this build's generation (also `stockctl lots`,
/// `crate::lots`).
pub(crate) fn inspect(path: &Path) -> Result<Connection, PackagesError> {
    let conn =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(storage)?;
    let found: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(storage)?;
    if found == 0 {
        return Err(PackagesError::RuntimeDbMissing {
            path: path.display().to_string(),
            detail: "exists but was never initialised by stock-runtime",
        });
    }
    if found != sqlite::RUNTIME_SCHEMA_VERSION {
        return Err(PackagesError::SchemaGeneration {
            path: path.display().to_string(),
            found,
            expected: sqlite::RUNTIME_SCHEMA_VERSION,
        });
    }
    Ok(conn)
}

/// Refuses every lease row that is not the runtime's, released.
///
/// `pid = 0` is the row [`WriterConnection::release_lease`] leaves: it keeps the
/// fencing token and names no process. Anything else names a writer that has
/// not let go, live or not.
fn require_released(conn: &Connection) -> Result<(), PackagesError> {
    let mut statement = conn
        .prepare("SELECT writer, pid FROM writer_lease ORDER BY lease_id")
        .map_err(storage)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(storage)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(storage)?;
    for (writer, pid) in rows {
        if writer != WriterId::StockRuntime.code() || pid != 0 {
            return Err(PackagesError::LeaseHeld {
                holder: format!("{writer} pid {pid}"),
            });
        }
    }
    Ok(())
}

/// `path` as an SQLite URI that opens it read-write and never creates it
/// (`mode=rw`). `%`, `?` and `#` are the characters a URI path must escape;
/// every other character, backslash separators aside, passes through.
fn existing_file_uri(path: &Path) -> Result<String, PackagesError> {
    let absolute = std::path::absolute(path).map_err(|error| {
        PackagesError::Storage(DomainError::Sqlite(format!(
            "{} cannot be made absolute: {error}",
            path.display()
        )))
    })?;
    let text = absolute.to_str().ok_or_else(|| {
        PackagesError::Storage(DomainError::Sqlite(format!(
            "{} is not valid UTF-8",
            absolute.display()
        )))
    })?;
    #[cfg(windows)]
    let text = text
        .strip_prefix(r"\\?\")
        .unwrap_or(text)
        .replace('\\', "/");
    let mut uri = String::from("file:");
    if !text.starts_with('/') {
        uri.push('/');
    }
    for character in text.chars() {
        match character {
            '%' => uri.push_str("%25"),
            '?' => uri.push_str("%3f"),
            '#' => uri.push_str("%23"),
            other => uri.push(other),
        }
    }
    uri.push_str("?mode=rw");
    Ok(uri)
}

/// Claims `runtime.sqlite` at `path` as its writer, at `now_ns`, without ever
/// creating the file.
fn open_existing_writer(path: &Path, now_ns: i64) -> Result<WriterConnection, PackagesError> {
    sqlite::open_with_wal_at(
        Path::new(&existing_file_uri(path)?),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
        now_ns,
        LeasePolicy::DEFAULT,
    )
    .map_err(|error| match error {
        DomainError::LeaseHeld => PackagesError::LeaseHeld {
            holder: "a live writer that claimed it after it was checked".to_owned(),
        },
        _ if !path.is_file() => PackagesError::RuntimeDbMissing {
            path: path.display().to_string(),
            detail: "disappeared before it could be opened",
        },
        other => PackagesError::Storage(other),
    })
}

/// The runtime's writer lease, held for one command.
///
/// [`Claim::release`] releases it and reports how that went; if the claim is
/// dropped without it — a panic unwinding through the command — `Drop`
/// releases it, so an aborted command does not leave the file claimed by a
/// process that is about to exit.
pub(crate) struct Claim {
    /// The writer, under the claimed lease.
    pub(crate) writer: WriterConnection,
    released: bool,
}

impl Claim {
    /// Releases the lease, and says how that went.
    pub(crate) fn release(mut self) -> Result<(), DomainError> {
        self.released = true;
        self.writer.release_lease()
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        if let Err(error) = self.writer.release_lease() {
            // Nothing can be returned from here. The row keeps naming this
            // process, which the next claim refuses as LEASE_HELD and the
            // runtime's next boot reports as a dirty restart — loud, not lost.
            eprintln!("stockctl packages: runtime.sqlite's writer lease was not released: {error}");
        }
    }
}

/// Claims `runtime.sqlite` as its writer, runs `command` with the claim
/// instant, and releases the lease whatever the command did.
///
/// The clock is read immediately before the claim, so the instant the lease
/// is claimed at — and every row the command writes, which carries it — is
/// not an instant taken before compilation or an earlier check.
fn with_writer<T>(
    state_dir: &Path,
    clock: &dyn LeaseClock,
    command: impl FnOnce(&mut WriterConnection, i64) -> Result<T, PackagesError>,
) -> Result<T, PackagesError> {
    let path = existing_database(state_dir)?;
    let (mut claim, at) = claim_runtime_writer(&path, clock)?;
    let outcome = command(&mut claim.writer, at);
    match claim.release() {
        Ok(()) => outcome,
        Err(error) => Err(PackagesError::LeaseRelease {
            outcome: match &outcome {
                Ok(_) => "the command completed and its writes are committed".to_owned(),
                Err(refusal) => format!("the command was refused ({}): {refusal}", refusal.code()),
            },
            error,
        }),
    }
}

/// Claims the existing `runtime.sqlite` at `path` as its writer — a released lease only, of this
/// build's generation, never created — at a clock reading taken immediately before the claim,
/// and returns the claim with that instant (the module doc's rules; [`with_writer`] and
/// `stockctl lots`, `crate::lots`). The caller releases it ([`Claim::release`]).
pub(crate) fn claim_runtime_writer(
    path: &Path,
    clock: &dyn LeaseClock,
) -> Result<(Claim, i64), PackagesError> {
    require_released(&inspect(path)?)?;
    let at = now(clock)?;
    let claim = Claim {
        writer: open_existing_writer(path, at)?,
        released: false,
    };
    Ok((claim, at))
}

#[cfg(test)]
mod tests {
    //! What the integration golden cannot reach through the public API: the
    //! claim's own refusal to create a file, the drop guard, and the report of
    //! a read-back failure.

    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use stock_domain::sqlite::{self, LeasePolicy, SystemClock, WriterId};

    use super::{PackagesError, open_existing_writer, settled, with_writer};

    const T0: i64 = 1_758_400_000_000_000_000;

    /// A temporary directory, removed on drop.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Temp {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "stock-host-packages-{}-{}-{name}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).expect("temporary directory");
            Temp(path)
        }

        /// A runtime database left by a clean stop.
        fn booted(name: &str) -> Temp {
            let temp = Temp::new(name);
            sqlite::open_with_wal_at(
                &temp.db(),
                WriterId::StockRuntime,
                sqlite::RUNTIME_DDL,
                sqlite::RUNTIME_SCHEMA_VERSION,
                sqlite::durability_for(WriterId::StockRuntime),
                T0,
                LeasePolicy::DEFAULT,
            )
            .expect("booted")
            .release_lease()
            .expect("stopped");
            temp
        }

        fn db(&self) -> PathBuf {
            self.0.join("runtime.sqlite")
        }

        fn lease_pid(&self) -> i64 {
            rusqlite::Connection::open(self.db())
                .expect("readable")
                .query_row("SELECT pid FROM writer_lease", [], |row| row.get(0))
                .expect("one lease row")
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn siblings_of(db: &Path) -> Vec<PathBuf> {
        ["", "-wal", "-shm", "-journal"]
            .iter()
            .map(|suffix| {
                let mut name = db.as_os_str().to_owned();
                name.push(suffix);
                PathBuf::from(name)
            })
            .collect()
    }

    /// The claim itself never creates the database: a file missing when the
    /// open happens stays missing, with no WAL or journal left beside it.
    #[test]
    fn the_claim_never_creates_the_database() {
        let temp = Temp::new("absent");
        let missing = temp.db();
        let refusal = open_existing_writer(&missing, T0).expect_err("nothing to open");
        assert_eq!(refusal.code(), "RUNTIME_DB_MISSING", "{refusal}");
        for path in siblings_of(&missing) {
            assert!(!path.exists(), "{} was created", path.display());
        }
    }

    /// The URI escapes what SQLite would read as query or fragment, so a state
    /// directory named with them is still the directory that was named.
    #[test]
    fn the_claim_opens_a_directory_whose_name_needs_escaping() {
        // `?` is not a legal file-name character on Windows; `#`, `%` and a space still need URI escaping there.
        let temp = Temp::booted(if cfg!(windows) {
            "a#b%c d"
        } else {
            "a?b#c%d e"
        });
        let mut writer = open_existing_writer(&temp.db(), T0 + 1).expect("claimed");
        writer.release_lease().expect("released");
        assert_eq!(temp.lease_pid(), 0);
        let stray: Vec<_> = std::fs::read_dir(&temp.0)
            .expect("listable")
            .map(|entry| entry.expect("entry").file_name())
            .filter(|name| !name.to_string_lossy().starts_with("runtime.sqlite"))
            .collect();
        assert!(stray.is_empty(), "files beside runtime.sqlite: {stray:?}");
    }

    /// A command that panics under the lease still releases it.
    #[test]
    fn a_panic_under_the_lease_still_releases_it() {
        let temp = Temp::booted("panic");
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = with_writer::<()>(&temp.0, &SystemClock, |_, _| {
                panic!("the command fails midway")
            });
        }));
        assert!(unwound.is_err(), "the panic propagates");
        assert_eq!(temp.lease_pid(), 0, "released by the guard");
    }

    /// After the swap a failed read-back is reported beside the new revision,
    /// never as a refusal: the pointer moved.
    #[test]
    fn a_failed_read_back_is_reported_beside_the_moved_pointer() {
        let (active, readback_error) = settled(
            4,
            Err(PackagesError::Corrupt {
                reason: "unreadable".to_owned(),
            }),
        );
        assert_eq!(active, None);
        let readback_error = readback_error.expect("reported");
        assert!(
            readback_error.contains("moved to revision 4") && readback_error.contains("CORRUPT"),
            "{readback_error}"
        );
    }
}
