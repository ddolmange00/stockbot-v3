//! SQLite WAL mutable runtime state (`ARCHITECTURE.md` §6, `IN-0011.md` §12,
//! IN-0012 P0-5).
//!
//! Three files, one writer each: `runtime.sqlite` = `stock-runtime`,
//! `execution.sqlite` = `stock-execd`, `human.sqlite` = `stock-surface`.
//! [`open_with_wal`] is the only sanctioned way in.
//!
//! `runtime.sqlite` also carries the strategy registry and deployment sets
//! ([`registry`]): retiring a package has to count the positions still pinned to
//! it, and that read and the decision it justifies must share one transaction.
//!
//! Open sequence, in this order for a reason:
//!
//! 1. open the file and read `PRAGMA user_version`. A generation this build has
//!    no migration for — unreleased, or newer than this build — is refused
//!    before anything touches the file
//!    ([`DomainError::SchemaMigrationUnavailable`]);
//! 2. a known older generation is migrated in one transaction
//!    ([`migrate::migrate`]): schema, rows and `user_version` move together or
//!    not at all — together with the caller's [`migrate::MigrationRepair`], if
//!    it opened through [`open_with_wal_repairing`];
//! 3. prepare [`LEASE_DDL`] and the caller's DDL/version in one transaction;
//! 4. only after schema preparation, claim the lease in that same transaction;
//! 5. commit schema and ownership together, or roll both back on failure.
//!
//! A process that loses the lease race therefore never commits DDL to tables it
//! does not own; failed bootstrap cannot leave an authoritative lease behind.
//!
//! **Why the migration precedes the lease.** Claiming the lease means reading
//! `writer_lease.heartbeat_ns`, and generation 1 of `migrations/lease.sql` named
//! that column `heartbeat_unix_s` — so on an unmigrated generation-1 file the
//! lease cannot be read at all, and converting it is the first step of every
//! generation-1 migration ([`migrate::RUNTIME_MIGRATIONS`]). Exclusion during the
//! migration comes from `BEGIN IMMEDIATE`, which SQLite grants to one connection
//! at a time, plus the `user_version` re-read inside that transaction: a
//! contender either waits and then finds nothing left to do, or fails to open.
//! Because the migration *carries the lease row forward* instead of clearing it,
//! the claim that follows still sees a live foreign lease and still refuses with
//! [`DomainError::LeaseHeld`].
//!
//! Residual, accepted while `data/state/` holds no file: a **live** writer from
//! the older generation has its file rewritten under it and fails on its next
//! heartbeat. That is loud and not a torn write, but it is a stop, so an
//! in-place upgrade still belongs in a maintenance window.
//!
//! **Fencing is enforced, not advised.** The connection is private: every write
//! goes through [`WriterConnection::write_transaction`], which re-reads the lease
//! token inside `BEGIN IMMEDIATE` and aborts with [`DomainError::LeaseLost`] if
//! another process has taken over. A stale writer therefore cannot write at all,
//! rather than depending on it to remember to call
//! [`WriterConnection::renew_lease`] first.
//!
//! **The clock is an input, not an ambient fact** (IMP-CODE-RULES §12). Every
//! expiry decision is made by a function that was handed `now_ns`:
//! [`open_with_wal_at`], [`WriterConnection::renew_lease_at`],
//! [`WriterConnection::lease_health_at`] and [`LeasePolicy::is_live`]. The single
//! place in this crate that reads the host clock is [`SystemClock::now_ns`],
//! which the convenience wrappers [`open_with_wal`] and
//! [`WriterConnection::renew_lease`] call on the caller's behalf. That is what
//! lets 29.999s / 30.000s / 30.001s be tested as themselves instead of being
//! approximated with a sleep.

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::error::DomainError;

pub mod day_records;
pub mod ipc;
pub mod migrate;
pub mod registry;
pub mod research;

use migrate::DbKind;

code_enum! {
    /// The single authoritative writer of one SQLite file.
    pub enum WriterId {
        /// `data/state/runtime.sqlite`.
        StockRuntime => "STOCK_RUNTIME",
        /// `data/state/execution.sqlite`.
        StockExecd => "STOCK_EXECD",
        /// `data/state/human.sqlite`.
        StockSurface => "STOCK_SURFACE",
    }
}

code_enum! {
    /// How hard a commit is pushed to stable storage.
    pub enum Durability {
        /// `synchronous = NORMAL`. In WAL mode a commit can be lost to a power
        /// cut, but not to a process crash.
        Normal => "NORMAL",
        /// `synchronous = FULL`. Every commit is fsynced.
        Full => "FULL",
    }
}

/// Durability for one writer.
///
/// All three writers carry irreversible command/receipt evidence. FULL commits
/// make durable-before-action survive power loss as well as process crashes.
pub const fn durability_for(writer: WriterId) -> Durability {
    match writer {
        WriterId::StockExecd | WriterId::StockRuntime | WriterId::StockSurface => Durability::Full,
    }
}

/// `writer_lease`, applied to every state database before its own DDL.
pub const LEASE_DDL: &str = include_str!("../migrations/lease.sql");

/// Columns of `writer_lease`, in declaration order.
///
/// Exported so the schema document and the DDL cannot drift apart unnoticed —
/// `lease_token` was present in one and missing from the other (IN-0012 P0-5).
pub const WRITER_LEASE_COLUMNS: [&str; 6] = [
    "lease_id",
    "writer",
    "pid",
    "lease_token",
    "acquired_at_ns",
    "heartbeat_ns",
];

/// `open_positions` columns that `open_positions_pin_is_immutable` freezes.
///
/// The `PositionPin` axes: which package entered the lot, which scenario
/// originated it, which position policy manages it, which decision opened it,
/// and the one strategy allowed to manage it. Exported for the same reason as
/// [`WRITER_LEASE_COLUMNS`] — a column added to the pin and forgotten in the
/// trigger is a silently mutable pin, so the test drives its `UPDATE` attempts
/// off this array rather than restating the list.
pub const OPEN_POSITION_PIN_COLUMNS: [&str; 8] = [
    "management_owner_strategy",
    "strategy_package_id",
    "package_hash",
    "package_version",
    "originating_scenario_id",
    "originating_scenario_revision",
    "position_policy_version",
    "entry_decision_id",
];

/// Strategy registry half of [`RUNTIME_DDL`], exported so a test can name its
/// tables separately from the mutable-state half.
///
/// It is not a database of its own: retiring a package has to count the
/// positions still pinned to it, and SQLite offers no cross-file atomicity.
pub const REGISTRY_DDL: &str = include_str!("../migrations/registry.sql");

/// Transport checkpoint and outbox schema shared by both IPC peers.
pub const IPC_DDL: &str = include_str!("../migrations/ipc.sql");

/// The runtime's transport checkpoint and outbox (generation 27,
/// `migrations/ipc_runtime.sql`): [`IPC_DDL`] with the `EXECUTION_LIVE`
/// channel, the runtime's second execution link — to the live accounts' execd
/// (`plan/impl/STAGE-BOUNDARIES.md` §9-5). `execution.sqlite` keeps
/// [`IPC_DDL`]: an execd holds one link.
pub const IPC_RUNTIME_DDL: &str = include_str!("../migrations/ipc_runtime.sql");

/// Covering range index for bounded acknowledged-frame retention, shared by IPC peers.
pub const IPC_RETENTION_DDL: &str = include_str!("../migrations/ipc_retention.sql");

/// Range index for bounded broker-truth restatement receipt retention, shared
/// by IPC peers (runtime generation 13, execution generation 7).
pub const RECEIPT_RETENTION_DDL: &str = include_str!("../migrations/receipt_retention.sql");

/// Durable semantic execution journal shared by the two single-writer peers.
pub const EXECUTION_CHAIN_DDL: &str = include_str!("../migrations/execution_chain.sql");
/// Runtime capital and lot-consumer persistence.
pub const RUNTIME_EXECUTION_DDL: &str = include_str!("../migrations/runtime_execution.sql");
/// Execd persist-before-adapter evidence and the broker submit ledger (paper and
/// live venues, generation 9).
pub const EXECD_EXECUTION_DDL: &str = include_str!("../migrations/execd_execution.sql");
/// Runtime observability: the IMP-90 soak sample series and the alert ledger.
pub const OBSERVABILITY_DDL: &str = include_str!("../migrations/observability.sql");
/// Research evidence: the IMP-70 §1 trial registry, its lake pins and the §12
/// reproducibility capsules — the input `lake_pins.v1` is produced from.
pub const RESEARCH_DDL: &str = include_str!("../migrations/research.sql");
/// Shadow runner lifecycle state: the `engine_delivery_seq` allocator, the
/// candidate registry and per-instrument Family, the No-Trade memory, the
/// decision tape, the runner journal, position state and committed capital
/// allocations (`plan/S8.md` §C, `IMP-70` §8/§10/§15).
pub const LIFECYCLE_DDL: &str = include_str!("../migrations/lifecycle.sql");
/// The runner's display valuation (`migrations/valuation.sql`, generation 10):
/// the current mark of each tracked instrument and what it makes of the
/// runner's own lots, scenarios, instruments and accounts. Part of
/// [`RUNTIME_DDL`].
pub const VALUATION_DDL: &str = include_str!("../migrations/valuation.sql");
/// Incremental runner common-truth projection, committed with its journal.
pub const TRUTH_CHECKPOINT_DDL: &str = include_str!("../migrations/truth_checkpoint.sql");
/// The entry-policy counterfactual arms (`migrations/counterfactual.sql`,
/// generation 14): an immutable observation ledger the Shadow runner writes
/// and no decision reads (`STRATEGY.md` §15 U5).
pub const COUNTERFACTUAL_DDL: &str = include_str!("../migrations/counterfactual.sql");
/// The candidate tags (`migrations/candidate_tags.sql`, generation 15): what
/// each discovered candidate's screen decided, written once by the Shadow
/// runner's display pass and read by no decision — the input of the tag-edge
/// measurement (`plan/MEA.md` MEA-5).
pub const CANDIDATE_TAG_DDL: &str = include_str!("../migrations/candidate_tags.sql");
/// The runner's display facts (`migrations/runner_facts.sql`, generation 17):
/// the sector cross-section its §3-3 grade reads, with each instrument's
/// sector, each instrument's latest `STRUCTURE.ZONES` fact, and the X-1 floor
/// it set for a session — a snapshot the Shadow runner's display pass
/// replaces and no decision reads (the desk-vs-runner audit, 2026-10-04 §A).
pub const RUNNER_FACTS_DDL: &str = include_str!("../migrations/runner_facts.sql");
/// The runner's published confluence bands (`migrations/runner_structure_confluence.sql`,
/// generation 23, SB-55): each instrument's latest `STRUCTURE.CONFLUENCE` fact with the bands
/// the runner's scenario factory reads, for the desk's pattern scenario.
pub const RUNNER_CONFLUENCE_DDL: &str =
    include_str!("../migrations/runner_structure_confluence.sql");
/// The scoped kill switches (`migrations/kill_scopes.sql`, generation 24, lead 46
/// 2026-10-13): a strategy's or an instrument's kill under an account — the account
/// kill's contract on that scope, moved by the operator's human command with the
/// account's control revision.
pub const KILL_SCOPES_DDL: &str = include_str!("../migrations/kill_scopes.sql");
/// A candidate's scenario revisions (`migrations/candidate_scenario_history.sql`, generation 25,
/// lead 46 2026-10-13): `candidate_record`'s `$.scenario` changes only to its next revision of
/// the same scenario, and the revision it replaces is kept, append-only.
pub const CANDIDATE_SCENARIO_HISTORY_DDL: &str =
    include_str!("../migrations/candidate_scenario_history.sql");
/// The judgment layer's display (`migrations/judge_view.sql`, generation 26, judgment-layer
/// design §14-2 G13): one row per (entity, machine) — the machine's state, memory, last chosen
/// row and what it waits for — replaced by the tick that changes the entity, read by the desk.
pub const JUDGE_VIEW_DDL: &str = include_str!("../migrations/judge_view.sql");
/// The runner's watch and candidate lists (`migrations/runner_candidate_lists.sql`, generation 28,
/// `plan/impl/FLOW-1018.md` §1-3 T1.3b): one snapshot of the lists, replaced by each publication,
/// and the append-only record of every move on and off them — display facts no decision reads.
pub const RUNNER_CANDIDATE_LISTS_DDL: &str =
    include_str!("../migrations/runner_candidate_lists.sql");

/// The research attempts (`migrations/research_attempt.sql`, generation 18):
/// each execution of a registered trial, its `RUNNING` start committed before
/// the run and its outcome after (`plan/MEA.md` MEA-15 §1).
pub const RESEARCH_ATTEMPT_DDL: &str = include_str!("../migrations/research_attempt.sql");

/// The management holds (`migrations/manage_hold_record.sql`, generation 19):
/// one row per contiguous episode of a lot's held decision — a ladder leg the
/// cash cannot carry, a protective sell waiting — with its evidence as an
/// object, lot-level and append-only.
pub const MANAGE_HOLD_DDL: &str = include_str!("../migrations/manage_hold_record.sql");

/// The account NAV history (`migrations/runtime_nav_point.sql`, generation
/// 20): one point per account per session close, the book at cost with its
/// flow-adjusted series and, where the valuation was complete, the
/// mark-to-market NAV — append-only, kept indefinitely.
pub const NAV_POINT_DDL: &str = include_str!("../migrations/runtime_nav_point.sql");

/// The capital actions applied to the execution lot book
/// (`migrations/runtime_lot_actions.sql`, generation 21, `plan/LIVE.md` LIVE-12):
/// one row per (account, instrument, ledger action, revision) with its share factor
/// and the last lot event it followed — append-only; fills stay as stated.
pub const LOT_ACTIONS_DDL: &str = include_str!("../migrations/runtime_lot_actions.sql");
/// The candidate supersessions (`migrations/candidate_supersession.sql`,
/// generation 17 in place): for each open candidate an operator closed
/// `SUPERSEDED` by a new version of its strategy (`stockctl packages
/// supersede`), the registered package of that version, who decided it and
/// when — the link the candidate's own record has no field for.
pub const CANDIDATE_SUPERSESSION_DDL: &str =
    include_str!("../migrations/candidate_supersession.sql");

/// The day's records (`migrations/day_records.sql`, generation 29, FIX-1025 B6): the A/B
/// candidates of a session with score, weights, indicators and scenario (`candidate_day`), the
/// C/D names (`candidate_day_names`), why a lot moved (`lot_note`, append-only) and the broker's
/// account at the close (`account_day`) — written by [`day_records`]. Not part of
/// [`RUNTIME_DDL`] until generation 29 is the one the release opens.
pub const DAY_RECORDS_DDL: &str = include_str!("../migrations/day_records.sql");

/// DDL for `runtime.sqlite`: mutable runtime state followed by [`REGISTRY_DDL`].
pub const RUNTIME_DDL: &str = concat!(
    include_str!("../migrations/runtime.sql"),
    include_str!("../migrations/registry.sql"),
    include_str!("../migrations/ipc_runtime.sql"),
    include_str!("../migrations/execution_chain.sql"),
    include_str!("../migrations/runtime_execution.sql"),
    include_str!("../migrations/runtime_control.sql"),
    include_str!("../migrations/observability.sql"),
    include_str!("../migrations/research.sql"),
    include_str!("../migrations/lifecycle.sql"),
    include_str!("../migrations/valuation.sql"),
    include_str!("../migrations/ipc_retention.sql"),
    include_str!("../migrations/truth_checkpoint.sql"),
    include_str!("../migrations/receipt_retention.sql"),
    include_str!("../migrations/counterfactual.sql"),
    include_str!("../migrations/candidate_tags.sql"),
    include_str!("../migrations/runner_facts.sql"),
    include_str!("../migrations/candidate_supersession.sql"),
    include_str!("../migrations/research_attempt.sql"),
    include_str!("../migrations/manage_hold_record.sql"),
    include_str!("../migrations/runtime_nav_point.sql"),
    include_str!("../migrations/runtime_lot_actions.sql"),
    include_str!("../migrations/runner_structure_confluence.sql"),
    include_str!("../migrations/kill_scopes.sql"),
    include_str!("../migrations/candidate_scenario_history.sql"),
    include_str!("../migrations/judge_view.sql"),
    include_str!("../migrations/runner_candidate_lists.sql"),
);

/// DDL for `runtime.sqlite` generation 29, **staged** (`plan/FIX-1025.md` B7): [`RUNTIME_DDL`]
/// without the retired tables (`migrate::RUNTIME_DROP_28_TO_29`) and with the day's records
/// ([`DAY_RECORDS_DDL`]). The files that keep some of their objects are staged under
/// `migrations/next/` — each a cut of its live file at statement boundaries, every kept
/// statement byte-identical — and replace their live files when generation 29 is the one the
/// release opens; until then nothing opens a file with this DDL.
pub const RUNTIME_DDL_29: &str = concat!(
    include_str!("../migrations/runtime.sql"),
    include_str!("../migrations/registry.sql"),
    include_str!("../migrations/ipc_runtime.sql"),
    include_str!("../migrations/execution_chain.sql"),
    include_str!("../migrations/runtime_execution.sql"),
    include_str!("../migrations/runtime_control.sql"),
    include_str!("../migrations/next/observability.sql"),
    include_str!("../migrations/next/lifecycle.sql"),
    include_str!("../migrations/ipc_retention.sql"),
    include_str!("../migrations/receipt_retention.sql"),
    include_str!("../migrations/runner_facts.sql"),
    include_str!("../migrations/candidate_supersession.sql"),
    include_str!("../migrations/manage_hold_record.sql"),
    include_str!("../migrations/runtime_nav_point.sql"),
    include_str!("../migrations/runtime_lot_actions.sql"),
    include_str!("../migrations/runner_structure_confluence.sql"),
    include_str!("../migrations/kill_scopes.sql"),
    include_str!("../migrations/next/candidate_scenario_rule.sql"),
    include_str!("../migrations/judge_view.sql"),
    include_str!("../migrations/day_records.sql"),
);
/// Schema generation of [`RUNTIME_DDL`]; bump it with any incompatible change.
///
/// Generation 2 added the registry tables. It was never released: it existed in
/// a working tree and no commit carries it, so no file can be of that generation
/// and [`migrate::RUNTIME_MIGRATIONS`] holds no path for it. A file that claims
/// generation 2 is refused, and the refusal says why.
///
/// Generation 3 is the capital-reservation split and `PENDING_CANCEL` (owner
/// decision GPT-REPLY-8c-0002, `plan/S8.md` §D): `capital_reservations` gains a
/// `reservation_class` column and its `state` vocabulary is replaced, and
/// `open_orders.state` accepts `PENDING_CANCEL`.
///
/// Generation 1 → 3 is migrated in place, atomically, and refuses the one value
/// it cannot decide (`capital_reservations.state = 'RESERVED'`) instead of
/// translating it. The mapping table is in
/// [`migrate::RUNTIME_MIGRATIONS`] and the rule is written out in
/// `migrations/runtime.sql`.
/// Generation 4 adds the local IPC checkpoint and transactional outbox.
/// Generation 5 adds the composed execution journal, the capital/lot consumer
/// and the atomic human control receipts.
/// Generation 6 adds the runtime observability tables ([`OBSERVABILITY_DDL`]):
/// the append-only IMP-90 soak sample series with its retention key, and the
/// durable alert ledger `plan/OPS.md` OPS-17 requires before any sink is
/// attempted. Purely additive, so the migration is the DDL itself.
///
/// Generation 7 closes two identity defects (`GPT-AUTO-CHECK-0056`):
/// `open_positions` gains the monotone `state_revision` that replaces wall
/// time as the position's optimistic-concurrency identity (P0-3);
/// `execution_accounts.fees_raw` splits into `open_fee_basis_raw`, the only fee
/// term the capital identity may carry, and `accrued_fee_raw`, the cumulative
/// reporting total that was being charged against cash a second time (P1-1).
/// The same generation adds `human_handoff_resolutions`, the durable terminal
/// fact that stops a protective handoff from claiming its lot forever (P0-2).
///
/// Generation 8 adds the research evidence tables ([`RESEARCH_DDL`]): the
/// IMP-70 §1 trial registry, the lake addresses each trial read, and the §12
/// reproducibility capsules. They are what
/// `stock_runtime::lake_pins::produce_lake_pins` consumes, so before this
/// generation the only input to the lake-GC pin gate was an operator-authored
/// evidence file. Purely additive, so the migration is the DDL itself.
///
/// Generation 9 adds the Shadow runner's lifecycle state ([`LIFECYCLE_DDL`],
/// owner decision 2026-09-24): the single `engine_delivery_seq` allocator, the
/// candidate registry and the latest Family per instrument, the No-Trade memory
/// with its reasons and later forward outcomes, the decision tape (runs, causal
/// links, seals), the runner journal, position state and committed capital
/// allocations. Before it, that state was the snapshot of one process's memory,
/// so a restart could not continue a run. Purely additive, so the migration is
/// the DDL itself.
///
/// Generation 10 adds the runner's display valuation ([`VALUATION_DDL`]:
/// `runtime_mark`, `runtime_valuation`) and the `phase` of `runtime_heartbeat`,
/// which the runtime now writes. The tables are additive and start empty; the
/// column is added with its `'UNKNOWN'` default, which no generation-9 row can
/// contradict because generation 9 had no heartbeat writer. Nothing on the
/// decision side reads either table.
/// Generation 11 adds [`IPC_RETENTION_DDL`] without changing frame or ACK semantics.
/// Generation 12 adds the common-truth checkpoint projection. It starts
/// empty; migration invents no market observations or readiness.
/// Generation 13 adds [`RECEIPT_RETENTION_DDL`] (an index only): no receipt,
/// frame or ACK changes meaning, and the migration deletes nothing — the
/// expired receipts are pruned afterwards in short chunks by their owner.
/// Generation 14 adds [`COUNTERFACTUAL_DDL`] (`counterfactual_arm`, the U5
/// entry-arm observation ledger): additive, empty at migration, and read by
/// no decision — no existing table changes.
/// Generation 15 adds [`CANDIDATE_TAG_DDL`] (`candidate_tag`, the tags each
/// candidate's screen decided): additive, empty at migration, read by no
/// decision — no existing table changes.
/// Generation 16 lets `runtime_heartbeat.execution_mode` say `PAPER`
/// (`ExecutionMode::Paper`, `plan/LIVE.md` LIVE-13 U4): the table is rebuilt
/// with its CHECK widened and every row copied unchanged — no value is
/// translated, none is refused.
/// Generation 17 adds [`RUNNER_FACTS_DDL`] (`runner_sector_rs`,
/// `runner_sector_member`, `runner_structure_zone`, `runner_session_floor`:
/// the runner's display facts the desk projects instead of labelling them
/// "not the runner's"): additive, empty at migration, read by no decision — no
/// existing table changes. `runner_session_floor` joined generation 17 in
/// place (2026-10-05) before any live file reached 17; a file already at 17
/// creates it on its next open, since the DDL runs on every open.
/// [`CANDIDATE_SUPERSESSION_DDL`] (`candidate_supersession`, the link from a
/// candidate an operator closed `SUPERSEDED` to the version that supersedes
/// it) joined generation 17 in place the same way and on the same day: an
/// additive table that starts empty, read by no decision.
/// Generation 18 adds [`RESEARCH_ATTEMPT_DDL`] (`research_attempt`, the
/// start and outcome of each research run of a registered trial — IMP-70 §1,
/// `plan/MEA.md` MEA-15 §1): additive, empty at migration (no attempt is
/// invented for the shadow trials recorded before it), read by no decision —
/// no existing table changes.
/// Generation 19 adds [`MANAGE_HOLD_DDL`] (`manage_hold_record`, the
/// management holds the runner decided, one row per contiguous episode):
/// additive, empty at migration (no hold is invented for the time before
/// it), read by no decision — no existing table changes.
/// Generation 20 adds [`NAV_POINT_DDL`] (`runtime_nav_point`, one NAV point
/// per account per session close, owner decision 2026-10-08): additive, empty
/// at migration (no point is invented for a session before it), read by no
/// decision — no existing table changes.
/// Generation 21 adds [`LOT_ACTIONS_DDL`] (`execution_lot_actions`, the capital
/// actions — split, reverse split, bonus issue — the runtime applied to its
/// execution lots, `plan/LIVE.md` LIVE-12): additive, empty at migration (no action
/// is invented for a lot held before it), no existing table or row changes. Binary
/// rollback across it is not possible once a row exists: an older build would
/// rebuild the lots from fills alone and lose the action.
/// Generation 22 lets a candidate close `LOT_CLOSED` (review C X1, lead 46
/// 2026-10-13): `candidate_record.terminal_reason`'s CHECK widens, a table
/// rebuild that carries every row unchanged
/// (`migrate::RUNTIME_CANDIDATE_LOT_CLOSED_21_TO_22`). A generation-21 build
/// refuses the file afterwards, so a binary rollback across it needs the
/// pre-migration copy of `runtime.sqlite`.
/// Generation 23 adds [`RUNNER_CONFLUENCE_DDL`] (`runner_structure_confluence`, SB-55 — the
/// runner's confluence bands for the desk's pattern scenario): additive, empty at migration (the
/// next display pass publishes the set), read by no decision — no existing table changes.
/// Generation 24 adds [`KILL_SCOPES_DDL`] (`kill_scopes`, the scoped kill switches, lead 46
/// 2026-10-13): additive, empty at migration (no scope is engaged before an operator engages
/// it), no existing table or row changes. A generation-23 build refuses the file afterwards, so
/// a binary rollback across it needs the pre-migration copy of `runtime.sqlite`.
/// Generation 25 adds [`CANDIDATE_SCENARIO_HISTORY_DDL`] (c2, lead 46 2026-10-13): generation 9's
/// `candidate_record_document_history_is_kept` refused every change of a set `$.scenario`, so the
/// durable tick could not write a scenario revision (TRADING-PIPELINE §7-3); it is replaced by
/// the same rule admitting the next revision of the same scenario (same `scenario_id`,
/// revision + 1), and the replaced revision is appended to `candidate_scenario_history`. No row changes;
/// the history starts empty. A generation-24 build refuses the file afterwards, so a binary
/// rollback across it needs the pre-migration copy of `runtime.sqlite`.
/// Generation 26 widens `human_handoff_resolutions` (`plan/impl/STAGE-BOUNDARIES.md` §9-3, lead 6e
/// 10-14): beside FILL, RECONCILE and EXPIRY it admits ISSUED and REFUSED — the runner issued or
/// refused a person's order — and APPLIED — it applied a person's command that sends no order,
/// a stop raise (lead 6e 10-15) — each with a registered `code`; the table is rebuilt, every row
/// carried with no code (`migrate::RUNTIME_MIGRATIONS` 25 → 26). It adds `human_handoff_waits`
/// (lead 6e 10-15): what a person's order handoff the runner holds back for a brake that clears
/// by itself waits on now, empty at migration. The judgment layer's display joins the same
/// generation ([`JUDGE_VIEW_DDL`], `judge_view`, judgment-layer design §14-2, lead 10-14): one row
/// per (entity, machine), empty at migration — the runner's first commit after the boot writes
/// the held lots' rows. A generation-25 build refuses the file afterwards, so a binary
/// rollback across it needs the pre-migration copy of `runtime.sqlite`.
/// Generation 27 admits the runtime's second execution link (`plan/impl/STAGE-BOUNDARIES.md`
/// §9-5): `ipc_session_state.channel` and `ipc_outbox.channel` gain `EXECUTION_LIVE`
/// ([`IPC_RUNTIME_DDL`]) — the session and outbox of the live accounts' execd. Both tables are
/// rebuilt, every row carried unchanged (`migrate::RUNTIME_MIGRATIONS` 26 → 27); no row is
/// added until the runtime opens the live link. A generation-26 build refuses the file
/// afterwards, so a binary rollback across it needs the pre-migration copy of `runtime.sqlite`.
/// Generation 28 adds the runner's watch and candidate lists (`plan/impl/FLOW-1018.md` §1-3,
/// T1.3b, lead 10-18 — [`RUNNER_CANDIDATE_LISTS_DDL`]): `runner_candidate_lists`, one snapshot
/// replaced by each publication, and `runner_candidate_list_events`, append-only. Additive and
/// empty at migration (`migrate::RUNTIME_MIGRATIONS` 27 → 28: the DDL itself, no RENAME, no CHECK
/// widened); the runner's next display pass publishes the lists. A generation-27 build refuses
/// the file afterwards, so a binary rollback across it needs the pre-migration copy of
/// `runtime.sqlite`.
pub const RUNTIME_SCHEMA_VERSION: i64 = 28;

/// DDL for `execution.sqlite`.
pub const EXECUTION_DDL: &str = concat!(
    include_str!("../migrations/execution.sql"),
    include_str!("../migrations/ipc.sql"),
    include_str!("../migrations/execution_chain.sql"),
    include_str!("../migrations/execd_execution.sql"),
    include_str!("../migrations/ipc_retention.sql"),
    include_str!("../migrations/receipt_retention.sql"),
);

/// DDL for `execution.sqlite` generation 10, **staged** as [`RUNTIME_DDL_29`] is: without
/// `execution_shadow_results` (`migrate::EXECUTION_DROP_9_TO_10`).
pub const EXECUTION_DDL_10: &str = concat!(
    include_str!("../migrations/execution.sql"),
    include_str!("../migrations/ipc.sql"),
    include_str!("../migrations/execution_chain.sql"),
    include_str!("../migrations/next/execd_execution.sql"),
    include_str!("../migrations/ipc_retention.sql"),
    include_str!("../migrations/receipt_retention.sql"),
);
/// Schema generation of [`EXECUTION_DDL`].
///
/// Generation 2 added `PENDING_CANCEL` to the `orders.state` CHECK. A
/// generation-1 build opening a generation-2 file would read an order state its
/// `OrderState` cannot parse, so the newer file is still refused by the older
/// build. The other direction is migrated: the widening is purely additive, so
/// [`migrate::EXECUTION_MIGRATIONS`] copies the rows unchanged and only the
/// `CHECK` moves.
/// Generation 3 adds the local IPC checkpoint and transactional outbox.
/// Generation 4 adds the composed execution journal and would-submit evidence.
///
/// Generation 5 adds `execution_shadow_results`, the durable `IMP-80` §9/§13
/// three-arm `ShadowTradeResult` ([`EXECD_EXECUTION_DDL`]). Generation 4 held
/// only the REALISTIC arm, and only as the `OrderEvent` fills it produced, so the
/// IDEAL and STRESSED arms were lost on restart and §8 calibration had nothing
/// durable to read. Purely additive, so the migration is the DDL itself — which
/// is also why [`migrate::EXECUTION_MIGRATIONS`] stops pointing its 3 → 4 step at
/// this constant and uses a frozen generation-4 copy instead: a step must produce
/// the generation it names.
/// Generation 6 adds [`IPC_RETENTION_DDL`] without changing frame or ACK semantics.
/// Generation 7 adds [`RECEIPT_RETENTION_DDL`], as runtime generation 13 does.
///
/// Generation 8 admits the `PAPER` execution mode (orders really sent to a
/// broker's simulated venue, no real money): `orders.execution_mode` and
/// `execution_would_submits.mode` gain `PAPER`, `real_submit_count` may exceed
/// zero on a `PAPER` row only, and `execution_broker_submits` records each paper
/// submit attempt PENDING before it is sent ([`EXECD_EXECUTION_DDL`]). The two
/// CHECK changes are table rewrites in [`migrate::EXECUTION_MIGRATIONS`]; a
/// generation-7 build refuses a generation-8 file, whose `PAPER` rows it cannot
/// parse, and the 4 → 5 step now uses a frozen generation-5 copy of the DDL.
///
/// Generation 9 admits the live venue (`plan/impl/STAGE-BOUNDARIES.md` §9-4,
/// 정민님 2026-10-14): `execution_would_submits.mode` gains `LIMITED_LIVE` and
/// `PRODUCTION_LIVE`, `real_submit_count` may exceed zero on those rows as on a
/// `PAPER` one, and `execution_broker_submits.venue` gains `TOSS`. Both are table
/// rebuilds carrying every row unchanged
/// (`migrate::EXECUTION_MIGRATIONS` 8 → 9); the 7 → 8 step now uses a frozen
/// generation-8 copy of [`EXECD_EXECUTION_DDL`]. A generation-8 build refuses a
/// generation-9 file, so a binary rollback across it needs the pre-migration copy
/// of `execution.sqlite`. Nothing here sends anything: a live order still needs
/// the account's ON evidence at preflight check 5. Generation 9 also holds
/// `toss_backup_stops`, the live venue's backup-stop ledger (safety audit
/// CRIT-1), created empty by the step's DDL.
pub const EXECUTION_SCHEMA_VERSION: i64 = 9;

/// DDL for `human.sqlite`.
pub const HUMAN_CONTROL_DDL: &str = include_str!("../migrations/human_control.sql");
/// The per-account live approval ledger of `human.sqlite`
/// (`migrations/human_live.sql`, generation 4, `plan/impl/STAGE-BOUNDARIES.md`
/// §9-2): one append-only row per accepted `LIVE_ENABLE` / `LIVE_DISABLE`.
pub const HUMAN_LIVE_DDL: &str = include_str!("../migrations/human_live.sql");
/// Atomic runtime command receipts and account controls.
pub const RUNTIME_CONTROL_DDL: &str = include_str!("../migrations/runtime_control.sql");
/// Human schema, including the append-only kernel journal.
pub const HUMAN_DDL: &str = concat!(
    include_str!("../migrations/human.sql"),
    include_str!("../migrations/human_control.sql"),
    include_str!("../migrations/human_live.sql"),
);
/// Schema generation of [`HUMAN_DDL`].
///
/// Generation 2 is the lease column rename alone — `migrations/human.sql` itself
/// is byte-identical to generation 1. [`LEASE_DDL`] is applied to all three files
/// and has no version constant of its own, so a file's lease shape is the
/// generation of the file it lives in; when `acquired_at_unix_s` /
/// `heartbeat_unix_s` became `*_ns`, `human.sqlite` changed with the other two
/// and only its number was left behind. The number is corrected here, and
/// [`migrate::HUMAN_MIGRATIONS`] carries a generation-1 file forward rather than
/// letting it open into a `no such column: heartbeat_ns`.
///
/// Generation 4 adds [`HUMAN_LIVE_DDL`] (`live_account_approvals`, the
/// per-account ON/OFF ledger execd's preflight check 5 reads,
/// `plan/impl/STAGE-BOUNDARIES.md` §9-2): additive and empty at migration — no
/// approval is invented; every account starts OFF. A generation-3 build refuses
/// the file afterwards, so a binary rollback across it needs the pre-migration
/// copy of `human.sqlite`.
pub const HUMAN_SCHEMA_VERSION: i64 = 4;

/// How long a lease stays valid without a heartbeat refresh: 30.000s.
///
/// A crashed writer must not lock the file forever, but the window has to be
/// wider than a normal heartbeat interval or a live writer would be evicted.
///
/// The boundary is inclusive and exact (owner decision, GPT-REPLY-8c-0002
/// Decision 3): an age of exactly 30.000s is **still held**; only a strictly
/// greater age may be taken over. See [`LeasePolicy::is_live`].
pub const LEASE_TTL_NS: i64 = 30_000_000_000;

/// How often a live writer refreshes its heartbeat: 5s, one sixth of the TTL.
///
/// Six chances to refresh before eviction is what makes a single missed
/// heartbeat a health signal ([`LeaseHealth`]) rather than a lost lease.
pub const LEASE_HEARTBEAT_NS: i64 = 5_000_000_000;

/// How long to wait on a locked database before giving up.
pub const BUSY_TIMEOUT_MS: u64 = 5_000;

/// Missed heartbeats after which a writer should stop taking on new risk.
///
/// Advisory, not a transfer of the lease: at 3 × 5s the lease still has 15s of
/// TTL left and the row still names us (GPT-PROPOSAL-8c-0002 §1 rec. 4).
pub const SELF_FENCE_MISSED_HEARTBEATS: i64 = 3;

const LEASE_ID: &str = "singleton";
// A released row retains the fencing generation but names no writer process.
const RELEASED_PID: i64 = 0;

/// Source of `now_ns` for lease decisions.
///
/// Exists so the expiry boundary can be tested at the nanosecond it is defined
/// at. Production uses [`SystemClock`]; nothing else in this crate reads a clock.
pub trait LeaseClock {
    /// Unix nanoseconds, or [`DomainError::SystemClock`] if the host clock is
    /// unusable. It never substitutes a default — a lease decision made on a
    /// fabricated instant is worse than no decision.
    fn now_ns(&self) -> Result<i64, DomainError>;
}

/// The one place in `stock-domain` that reads the host clock.
///
/// Every other lease function takes `now_ns` as an argument, so this adapter is
/// the whole surface a clock fault can enter through (IMP-CODE-RULES §12).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemClock;

impl LeaseClock for SystemClock {
    fn now_ns(&self) -> Result<i64, DomainError> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| DomainError::SystemClock(err.to_string()))?
            .as_nanos();
        i64::try_from(nanos).map_err(|err| DomainError::SystemClock(err.to_string()))
    }
}

/// Lease timing policy: how long a lease lives, how often it is refreshed, and
/// how long a contender waits on a locked file.
///
/// A struct rather than three loose constants because the three are only correct
/// relative to each other — a heartbeat interval at or above the TTL evicts the
/// live writer every time, and a zero of either disables the mechanism. [`new`]
/// refuses those combinations instead of documenting them.
///
/// [`new`]: LeasePolicy::new
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeasePolicy {
    ttl_ns: i64,
    heartbeat_ns: i64,
    busy_timeout_ms: u64,
}

impl Default for LeasePolicy {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl LeasePolicy {
    /// TTL 30.000s, heartbeat 5s, busy timeout 5s (owner decision, `plan/S8.md`
    /// §D). What [`open_with_wal`] uses.
    pub const DEFAULT: Self = Self {
        ttl_ns: LEASE_TTL_NS,
        heartbeat_ns: LEASE_HEARTBEAT_NS,
        busy_timeout_ms: BUSY_TIMEOUT_MS,
    };

    /// Builds a policy, refusing one that cannot work.
    ///
    /// `heartbeat_ns` must be positive and strictly below `ttl_ns`, and
    /// `busy_timeout_ms` must be positive: a contender that never waits turns
    /// every concurrent open into `SQLITE_BUSY`.
    pub fn new(ttl_ns: i64, heartbeat_ns: i64, busy_timeout_ms: u64) -> Result<Self, DomainError> {
        if ttl_ns <= 0 || heartbeat_ns <= 0 || busy_timeout_ms == 0 {
            return Err(DomainError::InvalidField {
                field: "LeasePolicy".to_owned(),
                reason: "ttl_ns, heartbeat_ns and busy_timeout_ms must be positive".to_owned(),
            });
        }
        if heartbeat_ns >= ttl_ns {
            return Err(DomainError::InvalidField {
                field: "LeasePolicy.heartbeat_ns".to_owned(),
                reason: "heartbeat interval must be shorter than the lease TTL".to_owned(),
            });
        }
        Ok(Self {
            ttl_ns,
            heartbeat_ns,
            busy_timeout_ms,
        })
    }

    /// Lease lifetime without a refresh, in nanoseconds.
    pub const fn ttl_ns(self) -> i64 {
        self.ttl_ns
    }

    /// Heartbeat interval, in nanoseconds.
    pub const fn heartbeat_ns(self) -> i64 {
        self.heartbeat_ns
    }

    /// How long a contender waits on a locked database.
    pub const fn busy_timeout_ms(self) -> u64 {
        self.busy_timeout_ms
    }

    /// Age of a heartbeat, refusing a clock that went backwards.
    ///
    /// `now_ns` earlier than the stored heartbeat means the host clock moved
    /// backwards (or the row was written by a host whose clock is ahead). That is
    /// a clock incident, not a negative age and never evidence for a takeover
    /// (GPT-PROPOSAL-8c-0002 §1 rows 18–19).
    pub fn age_ns(self, heartbeat_ns: i64, now_ns: i64) -> Result<i64, DomainError> {
        if now_ns < 0 {
            return Err(DomainError::SystemClock(format!(
                "now_ns must be a unix instant at or after the epoch, got {now_ns}"
            )));
        }
        now_ns.checked_sub(heartbeat_ns).map_or_else(
            || Err(DomainError::NumericOverflow),
            |age| {
                if age < 0 {
                    Err(DomainError::SystemClock(format!(
                        "clock went backwards: now_ns {now_ns} is before heartbeat_ns \
                         {heartbeat_ns}"
                    )))
                } else {
                    Ok(age)
                }
            },
        )
    }

    /// Whether a lease with this heartbeat is still held at `now_ns`.
    ///
    /// Live **iff** `now_ns - heartbeat_ns <= ttl_ns`. The boundary belongs here
    /// and nowhere else, so claim and health can never disagree about it
    /// (GPT-PROPOSAL-8c-0002 §1 rec. 1).
    pub fn is_live(self, heartbeat_ns: i64, now_ns: i64) -> Result<bool, DomainError> {
        Ok(self.age_ns(heartbeat_ns, now_ns)? <= self.ttl_ns)
    }

    /// Health of a lease this process holds.
    pub fn health(self, heartbeat_ns: i64, now_ns: i64) -> Result<LeaseHealth, DomainError> {
        let age_ns = self.age_ns(heartbeat_ns, now_ns)?;
        Ok(LeaseHealth {
            age_ns,
            missed_heartbeats: age_ns / self.heartbeat_ns,
            live: age_ns <= self.ttl_ns,
        })
    }
}

/// What a writer knows about its own lease at one instant.
///
/// Reported, not enforced. `stock-domain` cannot tell a protective exit from a
/// new entry, and the two must not be blocked alike: a self-fenced runtime stops
/// taking on new risk while its protective and reconcile paths keep writing
/// (GPT-PROPOSAL-8c-0002 §1 rows 15/22). Classifying a write is the runtime's
/// job; supplying the fact is this one's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeaseHealth {
    /// Time since the last successful heartbeat.
    pub age_ns: i64,
    /// Whole heartbeat intervals missed (`age_ns / heartbeat_ns`).
    pub missed_heartbeats: i64,
    /// Whether the lease is still held (`age_ns <= ttl_ns`).
    pub live: bool,
}

impl LeaseHealth {
    /// Whether the holder should stop authorizing new risk.
    ///
    /// True from [`SELF_FENCE_MISSED_HEARTBEATS`] missed heartbeats on, and it
    /// stays true once the lease is no longer live. It does not transfer the
    /// lease; only a successful fenced claim does.
    pub const fn self_fence_recommended(&self) -> bool {
        self.missed_heartbeats >= SELF_FENCE_MISSED_HEARTBEATS || !self.live
    }
}

/// An open state database whose writes are fenced by a lease token.
///
/// The connection is deliberately not reachable: [`WriterConnection::read`] and
/// [`WriterConnection::write_transaction`] are the whole API, and only the second
/// one can mutate. Both keep the caller from holding a raw `Connection` past a
/// lease takeover.
#[derive(Debug)]
pub struct WriterConnection {
    conn: Connection,
    token: u64,
    writer: WriterId,
    policy: LeasePolicy,
    /// Shared with every [`LeaseKeeper`] of this connection (`RenewalTurn`).
    turn: Arc<RenewalTurn>,
}

/// Turn-taking on the write lock between a [`WriterConnection`] and its own
/// [`LeaseKeeper`]s, inside one process.
///
/// SQLite's write lock is not fair. A keeper whose `BEGIN IMMEDIATE` finds it
/// taken sleeps in the busy handler (up to 100 ms a retry) and only wins if the
/// lock happens to be free at the instant it wakes. A writer that runs write
/// transactions back to back — a reconcile burst, a catch-up — frees it for
/// microseconds between a `COMMIT` and its next `BEGIN`, so the keeper can miss
/// every gap for longer than the self-fence (three heartbeats) and the service
/// fences a lease nobody else could have touched (`LEASE_HEALTH_FAILED`).
///
/// A keeper that wants the lock raises `RenewalTurn::wanted` before its
/// `BEGIN IMMEDIATE`; the writer's next write waits for that renewal to end
/// (commit, refusal or busy timeout) before taking the lock again. The writer
/// never waits inside a transaction it holds, and never longer than its busy
/// timeout. Nothing about who may renew changes: the keeper's renewal is the
/// same fenced check under the same lock (`renew_locked`).
#[derive(Debug, Default)]
struct RenewalTurn {
    /// Keepers of this connection currently trying to renew.
    wanted: Mutex<u32>,
    released: Condvar,
}

impl RenewalTurn {
    /// Announces a renewal until the returned guard is dropped.
    fn want(&self) -> RenewalWanted<'_> {
        *self.wanted.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        RenewalWanted(self)
    }

    /// Waits, at most `limit`, until no keeper of this connection is trying to
    /// renew. Called by the writer before it takes the write lock.
    fn yield_to_renewal(&self, limit: Duration) {
        let wanted = self.wanted.lock().unwrap_or_else(PoisonError::into_inner);
        if *wanted == 0 {
            return;
        }
        let _ = self
            .released
            .wait_timeout_while(wanted, limit, |wanted| *wanted > 0);
    }
}

/// A keeper's renewal in progress (`RenewalTurn::want`).
struct RenewalWanted<'a>(&'a RenewalTurn);

impl Drop for RenewalWanted<'_> {
    fn drop(&mut self) {
        let mut wanted = self.0.wanted.lock().unwrap_or_else(PoisonError::into_inner);
        *wanted = wanted.saturating_sub(1);
        drop(wanted);
        self.0.released.notify_all();
    }
}

impl WriterConnection {
    /// Role this connection claimed.
    pub const fn writer(&self) -> WriterId {
        self.writer
    }

    /// Fencing token of the lease this connection acquired.
    pub const fn token(&self) -> u64 {
        self.token
    }

    /// Timing policy this lease was claimed under.
    pub const fn policy(&self) -> LeasePolicy {
        self.policy
    }

    /// Runs a read-only closure. No lease check: reading with a stale lease is
    /// harmless, and blocking it would stop a demoted process from diagnosing
    /// why it was demoted.
    pub fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DomainError>,
    ) -> Result<T, DomainError> {
        f(&self.conn)
    }

    /// Runs a write inside `BEGIN IMMEDIATE`, but only if we still hold the lease.
    ///
    /// The token is re-read *inside* the transaction, so a takeover cannot slip
    /// between the check and the write. If the closure returns `Err`, or the
    /// token has moved, the transaction is rolled back and nothing is persisted.
    ///
    /// A renewal this connection's keeper is attempting goes first
    /// (`RenewalTurn`): back-to-back writes cannot starve the heartbeat.
    pub fn write_transaction<T>(
        &mut self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, DomainError>,
    ) -> Result<T, DomainError> {
        let writer = self.writer;
        let token = self.token;
        self.yield_to_keeper();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;

        if !lease_is_ours(&tx, writer, token)? {
            tx.rollback()?;
            return Err(DomainError::LeaseLost);
        }

        let value = match f(&tx) {
            Ok(value) => value,
            Err(err) => {
                tx.rollback()?;
                return Err(err);
            }
        };
        tx.commit()?;
        Ok(value)
    }

    /// Relinquishes this writer's authority without resetting the fencing token.
    ///
    /// The ownership check (role, current process and token) and release share
    /// `BEGIN IMMEDIATE`. A superseded or already released connection gets
    /// [`DomainError::LeaseLost`] and cannot release a successor's lease.
    /// The retained row has no owner (`pid = 0`); the next claim increments its
    /// token, so even an older connection in the same process stays fenced.
    ///
    /// Call explicitly at the lifecycle's release step, after draining and
    /// persisting work. Drop does not release: closing a handle is not evidence
    /// that shutdown work finished. SQLite failures propagate to the caller.
    pub fn release_lease(&mut self) -> Result<(), DomainError> {
        self.write_transaction(|tx| {
            tx.execute(
                "UPDATE writer_lease SET pid = ?2 WHERE lease_id = ?1",
                params![LEASE_ID, RELEASED_PID],
            )?;
            Ok(())
        })
    }

    /// Refreshes the heartbeat at the host clock's instant.
    ///
    /// Convenience wrapper over [`renew_lease_at`](Self::renew_lease_at) for
    /// callers that have no clock of their own.
    pub fn renew_lease(&self) -> Result<(), DomainError> {
        self.renew_lease_at(SystemClock.now_ns()?)
    }

    /// Refreshes the heartbeat if we still hold the lease with our token.
    ///
    /// Returns [`DomainError::LeaseLost`] when the row is gone, is held by
    /// another role or pid, carries a newer token, **or has already aged past the
    /// TTL**. The last case is the one that keeps a delayed heartbeat from
    /// reviving authority: a writer that went quiet for longer than the TTL was
    /// evictable while it slept, so it re-opens (and takes a new token) rather
    /// than backdating its way out of the gap — even if nobody happened to take
    /// the lease in the meantime.
    ///
    /// A `now_ns` before the stored heartbeat is [`DomainError::SystemClock`],
    /// never a renewal.
    pub fn renew_lease_at(&self, now_ns: i64) -> Result<(), DomainError> {
        self.yield_to_keeper();
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let outcome = self.renew_locked(now_ns);
        if outcome.is_err() {
            self.conn.execute_batch("ROLLBACK")?;
            return outcome;
        }
        self.conn.execute_batch("COMMIT")?;
        Ok(())
    }

    /// Body of [`renew_lease_at`](Self::renew_lease_at), inside the write lock.
    fn renew_locked(&self, now_ns: i64) -> Result<(), DomainError> {
        renew_locked(&self.conn, self.writer, self.token, self.policy, now_ns)
    }

    /// Before taking the write lock: lets a renewal one of this connection's
    /// keepers is attempting finish first, for at most the busy timeout.
    fn yield_to_keeper(&self) {
        self.turn
            .yield_to_renewal(Duration::from_millis(self.policy.busy_timeout_ms()));
    }

    /// A second connection to this database that renews *this* lease — same
    /// role, process and token — and nothing else ([`LeaseKeeper`]).
    ///
    /// The heartbeat can then be driven off the thread that writes, so a long
    /// write-side step (a boot, a heavy tick) no longer ages a lease the
    /// process still holds. It confers no authority: a keeper cannot claim,
    /// cannot revive a lapsed row and cannot renew a successor's.
    ///
    /// Its renewals take precedence over this connection's next write
    /// (`RenewalTurn`); a transaction already open is never interrupted, so
    /// one write transaction still delays a renewal by its whole length.
    pub fn keeper(&self) -> Result<LeaseKeeper, DomainError> {
        let path = self
            .conn
            .path()
            .filter(|path| !path.is_empty())
            .ok_or_else(|| {
                DomainError::Sqlite("a lease keeper needs a file database".to_owned())
            })?;
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_millis(self.policy.busy_timeout_ms()))?;
        Ok(LeaseKeeper {
            conn,
            writer: self.writer,
            token: self.token,
            policy: self.policy,
            turn: Arc::clone(&self.turn),
        })
    }

    /// Whether the lease row still names this role, this process and this
    /// token — ownership only, no age (the age is the renewer's to judge).
    pub fn holds_lease(&self) -> Result<bool, DomainError> {
        lease_is_ours(&self.conn, self.writer, self.token)
    }
}

/// Renews one [`WriterConnection`]'s lease from its own connection
/// ([`WriterConnection::keeper`]).
///
/// The rules are [`WriterConnection::renew_lease_at`]'s, in the same
/// `BEGIN IMMEDIATE`: the row must name this role, process and token, and must
/// still be live at `now_ns`; a lapsed row is [`DomainError::LeaseLost`], never
/// revived. It has no write API besides the heartbeat.
#[derive(Debug)]
pub struct LeaseKeeper {
    conn: Connection,
    writer: WriterId,
    token: u64,
    policy: LeasePolicy,
    turn: Arc<RenewalTurn>,
}

impl LeaseKeeper {
    /// Timing policy of the lease this keeper renews.
    pub const fn policy(&self) -> LeasePolicy {
        self.policy
    }

    /// Refreshes the heartbeat to `now_ns` if the lease is still ours and live.
    ///
    /// While it tries, the writer it keeps holds back its next write
    /// (`RenewalTurn`), so the lock is this renewal's as soon as the writer's
    /// current transaction ends.
    pub fn renew_at(&self, now_ns: i64) -> Result<(), DomainError> {
        let _wanted = self.turn.want();
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let outcome = renew_locked(&self.conn, self.writer, self.token, self.policy, now_ns);
        if outcome.is_err() {
            self.conn.execute_batch("ROLLBACK")?;
            return outcome;
        }
        self.conn.execute_batch("COMMIT")?;
        Ok(())
    }
}

/// The heartbeat under the write lock: ownership, then liveness, then the write.
fn renew_locked(
    conn: &Connection,
    writer: WriterId,
    token: u64,
    policy: LeasePolicy,
    now_ns: i64,
) -> Result<(), DomainError> {
    let held = read_lease(conn)?.ok_or(DomainError::LeaseLost)?;
    if !held.is_ours(writer, token) {
        return Err(DomainError::LeaseLost);
    }
    if !policy.is_live(held.heartbeat_ns, now_ns)? {
        return Err(DomainError::LeaseLost);
    }
    conn.execute(
        "UPDATE writer_lease SET heartbeat_ns = ?2 WHERE lease_id = ?1",
        params![LEASE_ID, now_ns],
    )?;
    Ok(())
}

impl WriterConnection {
    /// How healthy our own lease is at `now_ns`.
    ///
    /// Returns [`DomainError::LeaseLost`] if the row no longer names us — there
    /// is no health to report about a lease we do not hold.
    pub fn lease_health_at(&self, now_ns: i64) -> Result<LeaseHealth, DomainError> {
        let held = read_lease(&self.conn)?.ok_or(DomainError::LeaseLost)?;
        if !held.is_ours(self.writer, self.token) {
            return Err(DomainError::LeaseLost);
        }
        self.policy.health(held.heartbeat_ns, now_ns)
    }
}

/// The `writer_lease` row as stored.
#[derive(Clone, Debug)]
struct LeaseRow {
    writer: String,
    pid: i64,
    token: i64,
    heartbeat_ns: i64,
}

impl LeaseRow {
    /// Whether the row names this role, this process and this token.
    fn is_ours(&self, writer: WriterId, token: u64) -> bool {
        self.writer == writer.code()
            && self.pid == i64::from(std::process::id())
            && u64::try_from(self.token).is_ok_and(|held| held == token)
    }
}

/// Reads the singleton lease row, if there is one.
fn read_lease(conn: &Connection) -> Result<Option<LeaseRow>, DomainError> {
    let row = conn
        .query_row(
            "SELECT writer, pid, lease_token, heartbeat_ns FROM writer_lease WHERE lease_id = ?1",
            params![LEASE_ID],
            |row| {
                Ok(LeaseRow {
                    writer: row.get(0)?,
                    pid: row.get(1)?,
                    token: row.get(2)?,
                    heartbeat_ns: row.get(3)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// Whether the lease row still names this role, this process and this token.
fn lease_is_ours(conn: &Connection, writer: WriterId, token: u64) -> Result<bool, DomainError> {
    Ok(read_lease(conn)?.is_some_and(|held| held.is_ours(writer, token)))
}

/// Opens a state database in WAL mode, claims the writer lease, and applies `ddl`.
///
/// * `journal_mode = WAL` — readers never block the writer.
/// * `synchronous` follows `durability`; use [`durability_for`] unless you have a
///   measured reason not to.
/// * `schema_version` must be the constant that belongs to `ddl`
///   ([`RUNTIME_SCHEMA_VERSION`] with [`RUNTIME_DDL`], and so on), and `writer`
///   the role that owns that file — the migration path is chosen by
///   [`DbKind::for_writer`], so a mismatched pair migrates the wrong file.
/// * a live lease held by **any other process** — including another instance of
///   the same role — is [`DomainError::LeaseHeld`];
/// * the same role in the same process re-acquires (a reconnect), which bumps the
///   fencing token and makes the older [`WriterConnection`] unable to write.
///
/// Uses [`SystemClock`] and [`LeasePolicy::DEFAULT`]; [`open_with_wal_at`] takes
/// both explicitly.
pub fn open_with_wal(
    path: &Path,
    writer: WriterId,
    ddl: &str,
    schema_version: i64,
    durability: Durability,
) -> Result<WriterConnection, DomainError> {
    open_with_wal_at(
        path,
        writer,
        ddl,
        schema_version,
        durability,
        SystemClock.now_ns()?,
        LeasePolicy::DEFAULT,
    )
}

/// [`open_with_wal`] with the instant and the timing policy supplied by the
/// caller.
///
/// `now_ns` is both the expiry yardstick and the `acquired_at_ns` /
/// `heartbeat_ns` written to the row, so a caller that drives its own clock gets
/// a lease whose timeline is entirely its own.
///
/// `SQLITE_BUSY` (another connection holds the write lock past
/// [`LeasePolicy::busy_timeout_ms`]) surfaces as [`DomainError::Sqlite`] and
/// leaves the lease row untouched. It is a failure to claim, never a takeover —
/// an expired TTL does not preempt a live `BEGIN IMMEDIATE`
/// (GPT-PROPOSAL-8c-0001 §4.1).
pub fn open_with_wal_at(
    path: &Path,
    writer: WriterId,
    ddl: &str,
    schema_version: i64,
    durability: Durability,
    now_ns: i64,
    policy: LeasePolicy,
) -> Result<WriterConnection, DomainError> {
    open_with_wal_repairing(
        path,
        writer,
        ddl,
        schema_version,
        durability,
        now_ns,
        policy,
        &mut |_tx, _from, _to| Ok(()),
    )
}

/// [`open_with_wal_at`] with a [`migrate::MigrationRepair`] that runs inside the
/// migration transaction.
///
/// For the caller that owns the journal a migration step cannot read. The repair
/// sees the file after that step's SQL and before `PRAGMA user_version`, so the
/// restated rows and the generation that needs them commit once: a crash — or a
/// failing repair — leaves the old generation, and the next open performs both
/// again. Doing the same work after this function returns would publish the new
/// generation first and make the repair skippable forever
/// (GPT-AUTO-CHECK-0063 P0-2).
///
/// The repair runs only on a file that is actually migrated. A file already at
/// `schema_version`, and a file being bootstrapped (`user_version` 0), have no
/// step to repair.
// Eight arguments, because this is `open_with_wal_at` plus the repair; bundling
// them into a struct would give every existing caller a shape to fill in for a
// parameter it does not use.
#[allow(clippy::too_many_arguments)]
pub fn open_with_wal_repairing(
    path: &Path,
    writer: WriterId,
    ddl: &str,
    schema_version: i64,
    durability: Durability,
    now_ns: i64,
    policy: LeasePolicy,
    repair: migrate::MigrationRepair<'_>,
) -> Result<WriterConnection, DomainError> {
    let mut conn = connect(path, durability, policy)?;
    let found = migrate_found(&mut conn, writer, schema_version, repair)?;

    // Bootstrap is a migration too. Never publish writer ownership for a
    // partially installed schema (including when a DDL statement fails).
    let token = {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let expected = if found == 0 { 0 } else { schema_version };
        let current = tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
        if current != expected {
            return Err(DomainError::SchemaVersionMismatch {
                found: current,
                expected,
            });
        }
        tx.execute_batch(LEASE_DDL)?;
        tx.execute_batch(ddl)?;
        if found == 0 {
            tx.pragma_update(None, "user_version", schema_version)?;
        }
        let token = claim_locked(&tx, writer, now_ns, policy)?;
        tx.commit()?;
        token
    };

    Ok(WriterConnection {
        conn,
        token,
        writer,
        policy,
        turn: Arc::new(RenewalTurn::default()),
    })
}

/// Steps 1–2 of the open sequence alone: the file's generation is read and a
/// known older one migrated in one transaction (with `repair`), anything else
/// refused — no DDL, no lease. A file already at `schema_version`, or not yet
/// bootstrapped (`user_version` 0), is left as it is.
///
/// For the writer that has to stamp its lease claim *after* a migration:
/// [`open_with_wal_repairing`] is handed its claim instant before it migrates,
/// and a migration over a grown file runs for tens of seconds
/// (`execution.sqlite` 5 → 6 over 2.76 M outbox rows: 28.9 s, rehearsal
/// 2026-10-03). The lease it then claims is born that much older, and a keeper's
/// first renewal finds it past the TTL. Migrate with this first, sample the
/// clock, then open: the open finds nothing left to migrate.
pub fn migrate_file(
    path: &Path,
    writer: WriterId,
    schema_version: i64,
    durability: Durability,
    policy: LeasePolicy,
    repair: migrate::MigrationRepair<'_>,
) -> Result<(), DomainError> {
    let mut conn = connect(path, durability, policy)?;
    migrate_found(&mut conn, writer, schema_version, repair)?;
    Ok(())
}

/// `journal_size_limit` for every state database: the WAL file is truncated to
/// this size whenever a checkpoint resets it.
const WAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;

/// The connection every state-database open starts from.
fn connect(
    path: &Path,
    durability: Durability,
    policy: LeasePolicy,
) -> Result<Connection, DomainError> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_millis(policy.busy_timeout_ms()))?;

    // PRAGMA journal_mode returns the resulting mode; a refusal must be loud.
    let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(DomainError::Sqlite(format!(
            "journal_mode is '{mode}', expected 'wal' for {path:?}"
        )));
    }
    conn.pragma_update(None, "synchronous", durability.code())?;
    // A checkpoint that reaches the end of the WAL rewinds it but leaves the file
    // at its peak size; this cuts it back (10-25: runtime.sqlite-wal at 30.8 GB).
    // The pragma answers with the limit now in force, so it is read like journal_mode.
    let limit: i64 = conn.query_row(
        &format!("PRAGMA journal_size_limit = {WAL_SIZE_LIMIT_BYTES}"),
        [],
        |row| row.get(0),
    )?;
    if limit != WAL_SIZE_LIMIT_BYTES {
        return Err(DomainError::Sqlite(format!(
            "journal_size_limit is {limit}, expected {WAL_SIZE_LIMIT_BYTES} for {path:?}"
        )));
    }
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // `INSERT OR REPLACE` resolves a conflict by deleting the conflicting row,
    // and SQLite fires that row's delete triggers only under this setting.
    // Without it every "is immutable" DELETE trigger in the DDL is bypassed by
    // a REPLACE: an issued sequence reset, a closed candidate revived, a tape
    // link rewritten. No trigger in the DDL writes, so nothing recurses.
    conn.pragma_update(None, "recursive_triggers", "ON")?;
    Ok(conn)
}

/// Before any DDL: a known older generation is migrated in one transaction,
/// and anything else is refused. Never migrated blind, never rewritten by a
/// build that does not know what the file holds. Returns the generation found.
///
/// The migration precedes the lease because the lease row itself is part of
/// what a generation-1 file has in the wrong shape — see the module header.
fn migrate_found(
    conn: &mut Connection,
    writer: WriterId,
    schema_version: i64,
    repair: migrate::MigrationRepair<'_>,
) -> Result<i64, DomainError> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if found != 0 && found != schema_version {
        migrate::migrate_repairing(
            conn,
            DbKind::for_writer(writer),
            found,
            schema_version,
            repair,
        )?;
    }
    Ok(found)
}

/// Claim after schema preparation, inside the same BEGIN IMMEDIATE. Contenders
/// re-read ownership under the write lock; failed claims roll schema back too.
fn claim_locked(
    conn: &Connection,
    writer: WriterId,
    now_ns: i64,
    policy: LeasePolicy,
) -> Result<u64, DomainError> {
    let my_pid = i64::from(std::process::id());

    let previous_token = match read_lease(conn)? {
        Some(held) => {
            // A live lease owned by a different process is refused regardless of
            // role: two `stock-execd` instances are exactly as dangerous as one
            // `stock-execd` plus one `stock-runtime`. `is_live` is also where a
            // backwards clock becomes an error rather than an eviction.
            // An explicitly released row carries only the token high-water
            // mark. It cannot block an immediate restart in another process.
            if held.pid != RELEASED_PID
                && held.pid != my_pid
                && policy.is_live(held.heartbeat_ns, now_ns)?
            {
                return Err(DomainError::LeaseHeld);
            }
            // Our own row is still checked against the clock, so a claim can
            // never be granted on the strength of a timestamp from the future.
            policy.age_ns(held.heartbeat_ns, now_ns)?;
            held.token
        }
        None => {
            if now_ns < 0 {
                return Err(DomainError::SystemClock(format!(
                    "now_ns must be a unix instant at or after the epoch, got {now_ns}"
                )));
            }
            0
        }
    };

    let token = previous_token
        .checked_add(1)
        .ok_or(DomainError::NumericOverflow)?;

    conn.execute(
        "INSERT INTO writer_lease
           (lease_id, writer, pid, lease_token, acquired_at_ns, heartbeat_ns)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)
         ON CONFLICT (lease_id) DO UPDATE SET
           writer = excluded.writer,
           pid = excluded.pid,
           lease_token = excluded.lease_token,
           acquired_at_ns = excluded.acquired_at_ns,
           heartbeat_ns = excluded.heartbeat_ns",
        params![LEASE_ID, writer.code(), my_pid, token, now_ns],
    )?;

    u64::try_from(token).map_err(|_| DomainError::NumericOverflow)
}
