//! The execd side of the Shadow runner: one bounded, clockless step that turns
//! what execd holds into venue answers and hands broker truth back
//! (`WAVE3_CONTRACT` "Execd process", `plan/impl/IMP-80-SHADOW.md` §2, §10).
//!
//! [`ExecdDriver::tick`] is the whole loop body, and `now` is its only clock:
//!
//! 1. **Tape.** [`ShadowMarketFeed::advance`] brings the venue's tape up to
//!    `now` and never past it, before anything is driven, so every answer the
//!    venue gives in this tick is priced on the market as it stood at `now`.
//! 2. **Truth.** Every `(account, instrument)` of the reconcile scope (below)
//!    that is due — never answered, [`RECONCILE_INTERVAL_NS`] since its last
//!    answer, or left unanswered by an earlier tick — is answered from the
//!    venue's own book (`ShadowExecutionAdapter::observe`) through
//!    `HostService::reconcile_execution`, which writes execd's truth (its own:
//!    no frame of it goes to the runtime, FIX-1025 A11). First, the pair of every new intent this tick is about to drive
//!    whose truth at execd is not fresh is answered on the intent's request.
//! 3. **Drive.** Every intent `HostService::drive_queue` lists goes through
//!    `HostService::drive_execution` against the venue — intents this driver has
//!    driven before (a cancel attempt, a re-drive) first, then new ones, each
//!    part in queue order — at most [`MAX_DRIVES_PER_TICK`] per tick and only
//!    while execd's outbox has room ([`OUTBOX_BUDGET`]); the rest stays queued
//!    for the next tick. A contract refusal is recorded and the next intent is
//!    driven; a durable failure fences execd and ends the tick with the error.
//!    **After every drive the venue answered, that pair's truth is handed back
//!    at once.**
//! 4. **Progress.** With what the bounds leave, every working order
//!    `HostService::progress_queue` lists is driven the same way: the venue
//!    re-prices it on the tape up to `now` (`ExecutionAdapter::progress`) and
//!    answers with the fills execd lacks, and with the remainder's expiry once
//!    the order's deadline is on the tape. A resting order therefore fills when
//!    the market reaches it, and never earlier.
//!
//! # Why truth is restated between drives
//!
//! Every execution event sets its instrument's truth back to `RECOVERING`
//! (`execd_event` → `invalidate_truth`), and execd's preflight admits nothing but
//! a protective exit on an instrument whose truth is not `MATCHED` (check 4,
//! `RECONCILE_STATE`, and the ownership check). Without a reconcile between two
//! drives, the second entry, take-profit or discretionary exit on an instrument
//! in one tick is refused at preflight — and a refused order is terminal. The
//! venue is local and its book is whole the moment it answers, so its answer is
//! restated right away; an order this driver has seen before is driven before a
//! new one because its answer (a cancel acknowledged) moves the truth a new
//! intent on that instrument is about to be judged on. When the outbox has no
//! room for that restatement, the tick drives nothing more.
//!
//! # The reconcile scope
//!
//! Truth is restated for the pairs something is at stake on, not for the
//! whole universe (`STRATEGY.md` §9: HOT = "후보 대기·보유·주문만, 전
//! 유니버스 금지"; a full KR board is ~3,000 pairs, which one venue answered
//! at ~50 a second — a round of a minute, four times the validity):
//!
//! * a pair the venue's book trades (`ShadowExecutionAdapter::booked_pairs`):
//!   every position and every order, working or sealed, of the session;
//! * a pair something moved and that was not restated since (`dirty`);
//! * a pair the runner declared near entry — its HOT demand
//!   ([`ExecdDriver::set_demand`], `hot_demand.v1`: open positions, pending
//!   orders, candidates `OBSERVING` or `SCENARIO_READY`), since new risk on an
//!   instrument needs `MATCHED` truth *before* its first intent;
//! * a pair watched outright ([`ExecdDriver::watch`]).
//!
//! Every other pair is known — its tape is fed, an intent on it is driven —
//! and its truth lapses when its last answer's validity ends. That is the
//! gate working, not a gap: the runtime's planner and execd's preflight both
//! refuse new risk on a pair whose truth is not `MATCHED` and valid, and a
//! pair that becomes near entry is answered within an interval of the runner
//! saying so. An intent that reaches execd on a pair whose truth has lapsed
//! meanwhile has its pair answered on its request before it is driven; if
//! that answer cannot be made this tick, preflight judges the intent on the
//! truth there is, as it always did — an entry is refused, a protective exit
//! is not.
//!
//! # What the driver learns on the way through
//!
//! The venue is handed to the chain wrapped in a probe that forwards every call
//! and notes what the chain asked of it. That is how the driver learns the
//! account and instrument of an order it was never told about: the instrument
//! is registered with the feed (an intent on an instrument the tape does not
//! carry yet is refused by the venue this tick and priced the next, once the
//! tape has caught up) and the pair is watched from then on.
//!
//! # The venue's account book
//!
//! The Shadow venue is the broker in Shadow: it books the cash of every account
//! [`ShadowAccountConfig`] declares, the positions its own fills built and the
//! revision of every lot those fills touched, and preflight is priced against
//! that book (`ShadowExecutionAdapter::account`). Nothing injects it.
//!
//! # One Shadow venue per market, and paper venues beside them
//!
//! A driver holds one Shadow venue and its tape per market
//! ([`ExecdDriver::new`], [`ExecdDriver::with_venue`]): each books its own
//! market's accounts — the KR and US accounts are independent books
//! (`STRATEGY.md` §1) — and prices on its own market's tape. Beside them a
//! driver may hold paper venues ([`ExecdDriver::with_paper_venue`],
//! `kis_venue::KisPaperVenue`): one broker account each, in a market that
//! already has a Shadow venue, whose tape prices the paper order's preflight.
//!
//! **Every call is routed by account, never by market**: an account a Shadow
//! venue books goes to that venue, a paper account to its paper venue, and an
//! account no venue declares has no venue — its calls are refused and it is
//! not watched, whatever the number of venues. Nothing falls through to "the
//! only venue": an unknown account never reaches a Shadow book.
//!
//! A paper venue's intents go through `HostService::drive_broker_execution`
//! (the one send path), its fills arrive as notices
//! ([`KisPaperVenue::poll`](super::kis_venue::KisPaperVenue::poll)) and are
//! taken with `HostService::intake_execution`, its ambiguous sends are matched
//! to the broker's evidence and resolved only on a unique match, a working
//! order the notices cannot speak for (a gap in them, held fills, a `DAY`
//! order past its date) is restated from the broker's daily-order row
//! (`KisPaperVenue::check_working`), and its cash goes to the runtime as
//! `Wire::BrokerCash`. Its faults are its own ([`ExecdDriver::paper_status`]):
//! the whole-book reconcile Shadow readiness is judged on
//! ([`ExecdDriver::reconcile_book`]) never looks at a paper order, so a paper
//! outage cannot take the Shadow venue's READY down, and an answer a paper
//! venue cannot state degrades that venue — it never fails the tick.
//!
//! A paper send waits for the broker's answer (up to the venue's submit
//! wait), so a tick makes at most [`MAX_PAPER_SENDS_PER_TICK`] paper drives
//! that may send — protective exits and cancels before new risk — and the
//! Shadow loop is held up by one wait at most.
//!
//! # Live venues
//!
//! A live execd instance (`plan/impl/STAGE-BOUNDARIES.md` §9-5: live accounts
//! in their own execd, holding no paper key) holds live venues
//! ([`ExecdDriver::with_live_venue`], `toss_venue::TossLiveVenue`) the way a
//! paper execd holds paper venues: one Toss account each, in a market whose
//! Shadow venue's tape prices the live order's preflight (that Shadow venue
//! books no account of its own). A live venue's intents go through
//! `HostService::drive_live_execution` under the account's ON evidence (read
//! by the venue from `human.sqlite` every drive), its fills are the cumulative
//! steps of the broker's order rows against execd's record, its UNKNOWN sends
//! are resolved by the key's in-window re-request or a unique list match, a
//! working order the steps cannot speak for is restated from its row, its
//! cash goes to the runtime as `Wire::BrokerCash`, and each tick keeps one
//! broker-side backup stop per open lot the runtime holds
//! ([`ExecdDriver::set_live_protection`]). Live sends share the paper sends'
//! per-tick bound. Like a paper venue's, a live venue's trouble degrades that
//! venue and never fails the tick.
//!
//! # Accounts no venue books
//!
//! execd's book may hold orders of an account no venue of this driver books
//! (a paper venue left out of the deployment, an account dropped from the
//! Shadow config). A sealed order of it is left alone; a working one is never
//! seated into another account's book, and its intents are never answered by
//! a venue: the account is **isolated** ([`ExecdDriver::isolated`],
//! [`DriverReport::isolated`]) for an operator, and the tick goes on for every
//! other account.
//!
//! # The whole-book reconcile, and draining
//!
//! [`ExecdDriver::reconcile_book`] compares execd's whole durable book with
//! every venue's — the orders that reached the broker, the positions and the
//! cash — and names every disagreement. It writes nothing and sends nothing:
//! it is the evidence execd's broker conditions (`BROKER_READ`, `RECONCILE`)
//! and the §10 `RECONCILE_PENDING_BROKER` step are judged on in Shadow
//! (`crate::shadow_config::VenueReadiness`).
//!
//! While execd drains, routine restatements stop: no new risk is admitted and
//! the runtime is leaving, so a restatement would only be a frame nobody
//! acknowledges. A pair the venue answered for is still restated.
//!
//! # Restart
//!
//! A restarted venue starts with an empty book and an empty tape. On its first
//! tick the driver lets the feed rebuild the tape up to `now`, and seats every
//! order execd holds with its plan, its lot attribution and its
//! submission instant (`HostService::execution_book`,
//! `ShadowExecutionAdapter::restore_order`), so the venue's `ALL_ORDERS` answer
//! names every order again, its account book adds up to what it was, and a
//! working order is re-priced exactly as the uninterrupted venue would have
//! priced it.
//!
//! # A market's next session
//!
//! A Shadow venue is session-bound (its session's end prices `DAY` expiry), so
//! at a market's next local date execd puts a new venue in its place
//! ([`ExecdDriver::replace_venue`], `shadow_config::ShadowExecd::roll`) — that
//! market's alone. The new venue is "restarted" as above: its tape builds from
//! its own session's start (at the market's midnight, nothing yet) and execd's
//! orders of its accounts are seated at the next tick. Every other market's
//! venue keeps its book, its tape and its seating, and every paper and live
//! venue its slot (OVERHAUL-1103 R3: 2026-11-03 14:00 KST the US date roll
//! rebuilt every venue, and the KR one replayed its whole day's tape — both
//! execds held 119–127 s in the KR regular session, no sell going out). A venue
//! is replaced only while none of its orders is open
//! ([`ShadowExecutionAdapter::open_orders`]).
//!
//! # A venue that cannot be seated
//!
//! A refusal to seat one of execd's orders (`ShadowExecutionAdapter::restore_order`)
//! is that venue's alone: it stays unseated — its intents wait queued and its
//! pairs' truth is not stated, since its book would answer short of execd's
//! orders — said once per venue and cause among the tick's faults
//! ([`VENUE_SEAT_REFUSED`]) and tried again after [`SEAT_RETRY_BASE_NS`],
//! doubling to [`SEAT_RETRY_MAX_NS`]. Every other venue seats, reconciles and
//! drives as ever — protective exits included — and paper and live venues,
//! which need no Shadow book, go on too. Until 2026-11-03 such a refusal
//! failed the whole tick, every tick.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_execution::{FillAllocator, OrderEvent, OrderIntent, OrderRecord};

use super::kis_venue::{
    KisPaperVenue, PaperPreflight, PaperVenueStatus, SealedAverage, UnknownVerdict, WorkingVerdict,
};
use super::market_feed::{FeedAdvance, FeedError, ShadowMarketFeed};
use super::toss_venue::{
    BackupLedger, BackupOutcome, BackupStop, LiveLotProtection, LivePreflight, LiveVenueStatus,
    ReaskGate, TossLiveVenue,
};
use super::{
    BookReconcile, CrashPoint, ExecutionAdapter, IntentHandoff, KillSource, PreflightInput,
    ShadowExecutionAdapter,
};
use crate::service::{HostError, HostService, Time};
use stock_domain::execution::OrderState;

/// execd's backup-stop ledger for a live venue's sync
/// (`toss_venue::BackupLedger` over `HostService`, safety audit CRIT-1).
struct HostBackupLedger<'a> {
    host: &'a mut HostService,
    now: Time,
}

impl BackupLedger for HostBackupLedger<'_> {
    fn put(&mut self, account_id: &str, stop: &BackupStop) -> Result<(), String> {
        self.host
            .put_backup_stop(account_id, stop, self.now)
            .map_err(|error| error.to_string())
    }

    fn remove(&mut self, account_id: &str, symbol: &str) -> Result<(), String> {
        self.host
            .remove_backup_stop(account_id, symbol, self.now)
            .map_err(|error| error.to_string())
    }
}

/// One live venue's backup-stop step of a driver tick
/// ([`ExecdDriver::tick`], with the lots the runtime's `position_state` last
/// handed in, [`ExecdDriver::set_live_protection`]): the lake ledger's begun
/// share actions of every instrument the lots hold are read through execd's
/// own book (`HostService::share_actions_begun`) and stated to the venue
/// (`TossLiveVenue::note_ledger_actions`) first — the sync holds the lots'
/// rebases against them before a backup stop stands across one (8th audit
/// part B) — and the account's backup stops are then synced through execd's
/// ledger. A host with no lake named states nothing (T2.2 item 6: the seam
/// the wiring is tested on).
pub fn sync_live_backups(
    venue: &mut TossLiveVenue,
    host: &mut HostService,
    account: &str,
    lots: &[LiveLotProtection],
    now: Time,
) -> Vec<BackupOutcome> {
    let market = venue.market();
    let instruments: BTreeSet<String> = lots
        .iter()
        .map(|lot| lot.instrument.as_str().to_string())
        .collect();
    for instrument in instruments {
        if let Some(read) = host.share_actions_begun(account, market, &instrument, now) {
            let actions = read.map(|begun| {
                begun
                    .into_iter()
                    .map(|(identity, boundary_ns)| super::toss_venue::LedgerAction {
                        identity,
                        boundary_ns,
                    })
                    .collect()
            });
            venue.note_ledger_actions(&instrument, actions, now.unix_ns);
        }
    }
    let mut ledger = HostBackupLedger { host, now };
    venue.sync_backup_stops(lots, &mut ledger, now.unix_ns)
}

/// How far back a paper venue seats execd's sealed orders at its first tick
/// (working ones are always seated): late notices of a day's orders still
/// find their intent.
pub const PAPER_SEAT_WINDOW_NS: i64 = 2 * 86_400 * 1_000_000_000;

/// Most paper drives that may send (a new order, a cancel) one tick makes
/// (module doc, "One Shadow venue per market, and paper venues beside
/// them"): each waits up to its venue's submit wait for the broker's answer,
/// so this bounds what a paper send costs the Shadow loop to one wait.
pub const MAX_PAPER_SENDS_PER_TICK: usize = 1;

/// Why an account is isolated: execd's book holds an order of it that is
/// still working, and no venue books the account.
pub const ISOLATED_WORKING: &str =
    "a working order of an account no venue books: isolated, an operator decides";
/// Why an account is isolated: execd's book holds evidence of it (a three-arm
/// result, an intent) and no venue books the account.
pub const ISOLATED_NO_VENUE: &str = "an account no venue books: its orders are not driven";

/// The paper venue fault an account answer it cannot state raises.
const FAULT_ACCOUNT: &str = "account";
/// The paper venue fault a cash observation execd refused raises.
const FAULT_CASH: &str = "cash";

/// Whether an order in `state` works at the broker.
const fn working_order(state: OrderState) -> bool {
    matches!(
        state,
        OrderState::Submitted | OrderState::Ack | OrderState::Partial | OrderState::PendingCancel
    )
}

/// What one queued intent would ask of a paper venue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PaperDrive {
    /// The drive may send (a new order, a cancel): it may wait on the broker.
    may_send: bool,
    /// The order is new risk (it waits behind protective exits).
    new_risk: bool,
}

/// The accounts a Shadow venue books, each with the cash it opens with.
///
/// A declared input, like the venue's fees and latencies: nothing defaults it
/// (`STRATEGY.md` §15). It must be the figure the runtime's capital account for
/// the same account opens with (`HostService::initialize_execution_account`):
/// the two books start from it, and books that start apart never agree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShadowAccountConfig {
    accounts: BTreeMap<String, Money>,
}

impl ShadowAccountConfig {
    /// No account yet.
    pub fn new() -> ShadowAccountConfig {
        ShadowAccountConfig::default()
    }

    /// Declares `account_id` and the cash it opens with.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a blank account id, negative cash, or
    /// an account declared twice — a second figure for one account is a
    /// contradiction, not an update.
    pub fn with_account(
        mut self,
        account_id: &str,
        initial_cash: Money,
    ) -> Result<ShadowAccountConfig, DomainError> {
        let refuse = |reason: String| DomainError::InvalidField {
            field: "shadow_account".to_string(),
            reason,
        };
        if account_id.trim().is_empty() {
            return Err(refuse("the account id must not be blank".to_string()));
        }
        if initial_cash.raw() < 0 {
            return Err(refuse(format!(
                "{account_id} cannot open with negative cash (raw {})",
                initial_cash.raw()
            )));
        }
        if self.accounts.contains_key(account_id) {
            return Err(refuse(format!("{account_id} is declared twice")));
        }
        self.accounts.insert(account_id.to_string(), initial_cash);
        Ok(self)
    }

    /// Every declared account and its opening cash, in account order.
    pub fn accounts(&self) -> impl Iterator<Item = (&str, Money)> {
        self.accounts
            .iter()
            .map(|(account_id, cash)| (account_id.as_str(), *cash))
    }
}

/// One order as execd's durable book holds it (`HostService::execution_book`) —
/// what a restarted venue seats back (`ShadowExecutionAdapter::restore_order`).
#[derive(Clone, Debug)]
pub struct BookedOrder {
    /// The runtime's handoff: the order, and the plan behind it — the lots it
    /// trades and the price bound it holds cash at.
    pub handoff: IntentHandoff,
    /// Execd's record of the order.
    pub record: OrderRecord,
    /// Execd's attribution of the order's fills to its lots, once the order
    /// has a broker id.
    pub allocator: Option<FillAllocator>,
    /// The instant the order was submitted to the venue
    /// (`orders.submitted_at_ns`), once it was.
    pub submitted_at_ns: Option<i64>,
}

/// What execd's own book says of one pair (`HostService::book_holding`, SB-48
/// 3(b), lead 46 2026-10-13): the ground a broker balance is read against when
/// no daily-order row says what a working paper order became.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookHolding {
    /// The shares the account holds of the instrument by execd's book — each
    /// order's signed cumulative fills across the share actions on file
    /// (LIVE-12, the reconcile's rule); `None` when an action cannot be placed
    /// or read, and the balance is then no evidence.
    pub qty: Option<i64>,
    /// The pair's orders still working at the broker (neither terminal nor
    /// `INTENT`/`PREFLIGHT`), `UNKNOWN_RECOVERY` included.
    pub working: Vec<String>,
    /// The order asked about has a cancel attempt still open: a cancel was
    /// sent and its answer never came.
    pub cancel_open: bool,
    /// The pair's orders with a share filled (either side), in intent order:
    /// a holding's broker average is one order's only when that order is the
    /// only one here (`KisPaperVenue::sealed_average`).
    pub filled: Vec<String>,
}

/// Most intents one tick drives.
///
/// The same bound the host's own loop puts on its transport events per tick
/// (`local.rs`): a burst of intents is spread over ticks rather than holding
/// the loop that renews the lease and answers the peer. Whatever is left stays
/// in `drive_queue` and is counted in [`DriverReport::deferred`]. Drives that
/// enqueue frames usually meet [`OUTBOX_BUDGET`] first; this bound is the one
/// that holds for drives the venue refuses outright.
pub const MAX_DRIVES_PER_TICK: usize = 16;

/// How often each pair of the reconcile scope is reconciled when nothing
/// happened to it.
///
/// `[U]` prior: five seconds — five S1 bars, and far inside the validity below,
/// so one missed or refused reconcile never lets truth lapse. The venue is
/// local, so the interval is not a rate limit; it bounds how long an
/// instrument's truth can stay `RECOVERING` after an event this driver did not
/// cause (a runtime cancel applied on receipt, a restart). A pair the venue
/// answered for is reconciled at once, whatever the interval.
pub const RECONCILE_INTERVAL_NS: i64 = 5_000_000_000;

/// How long one reconcile answer stays valid (`ReconcileObservation::valid_until_ns`).
///
/// `[U]` prior: three reconcile intervals. New risk requires truth that is
/// `MATCHED` *and* still valid; a validity at or below the interval would make
/// freshness flicker between reconciles.
pub const RECONCILE_VALIDITY_NS: i64 = 3 * RECONCILE_INTERVAL_NS;

/// How long before its market's regular open a candidate pair enters the
/// reconcile scope (lead 46 2026-10-13 B (4)): a trigger at the open already
/// has a round of answers behind it. Thirty minutes (FIX-1021 A3): the KR
/// pre-open order window opens at 08:30, and a resting limit placed then reads
/// the pair's broker truth (a US pair's answers start 09:00 ET, its limit then
/// still ahead of the open).
pub const RECONCILE_PRE_OPEN_NS: i64 = 30 * 60 * 1_000_000_000;

/// Where a pair stands in its market's reconcile order (lead 46 2026-10-13
/// B (1) and the trigger refresh): lower first. Every pair of a tier before
/// [`ReconcileTier::Rest`] is taken before any of the rest, which go
/// round-robin from the market's cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReconcileTier {
    /// A position: the runner's (`OPEN_POSITION`), the venue's book, or a
    /// pair something moved and that was not restated since.
    Held,
    /// A working order (`PENDING_ORDER`).
    PendingOrder,
    /// A candidate whose scenario is ready, a starter candidate, or a pair
    /// watched outright.
    Ready,
    /// Every other candidate near entry.
    Rest,
}

/// One market's due reconcile pairs (account, instrument), each with its
/// [`ReconcileTier`].
type MarketReconcileQueue = Vec<(ReconcileTier, (String, String))>;

/// Most due pairs one tick reconciles before driving; the rest are taken
/// round-robin next tick. The restatements that follow a venue answer are not
/// counted against it — they are bounded by the drives.
pub const MAX_RECONCILES_PER_TICK: usize = 16;

/// Execd's bound on unacknowledged execution frames: past it every enqueue is
/// refused (`README`, "Outstanding execution admission is bounded at 64
/// frames"). The host does not export the constant, so it is restated here.
pub const EXECD_OUTSTANDING_FRAMES: u64 = 64;

/// The most frames one drive enqueues: its preflight, its submission and the
/// venue's bounded batch of sixteen events.
pub const DRIVE_FRAMES: u64 = 18;

/// The most unacknowledged execution frames at which a drive may still start.
///
/// A drive started at or below `EXECD_OUTSTANDING_FRAMES − DRIVE_FRAMES` never
/// meets execd's refusal half way through a venue answer, which would leave the
/// answer's tail unrecorded until a reconcile restated it. A reconcile is priced
/// the same way from the answer it is about to hand over
/// ([`reconcile_frames`]). A host liveness bound, not a trading parameter: the
/// frames drain as the peer acknowledges them.
pub const OUTBOX_BUDGET: u64 = EXECD_OUTSTANDING_FRAMES - DRIVE_FRAMES;

/// The frames execd enqueues to take `observation`: its truth frame, and for
/// every order the answer lists as working, the `Unknown` and
/// `ReconcileResolved` it replays the order through plus one event per fill it
/// names. Execd replays a working order even when the venue agrees with it (it
/// short-cuts only a sealed order that agrees), so a pair's restatement costs
/// more with every order resting on it.
pub fn reconcile_frames(observation: &super::ReconcileObservation) -> u64 {
    observation
        .orders
        .iter()
        .filter(|order| !order.state.is_terminal())
        .map(|order| 2 + u64::try_from(order.fills.len()).unwrap_or(u64::MAX))
        .fold(1_u64, u64::saturating_add)
}

/// Why a tick stopped.
#[derive(Debug, thiserror::Error)]
pub enum DriverError {
    /// The host failed durably (the writer is fenced) or refused outside a
    /// drive or a reconcile.
    #[error(transparent)]
    Host(#[from] HostError),
    /// The feed could not put the tape together.
    #[error(transparent)]
    Feed(#[from] FeedError),
    /// The venue refused to restore or to answer a reconcile.
    #[error("shadow venue refused: {0}")]
    Venue(#[from] DomainError),
}

/// A drive the host refused (`HostError::Contract`): nothing moved, the intent
/// stays queued.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DriveRefusal {
    /// The intent.
    pub intent_id: String,
    /// The host's reason.
    pub reason: String,
}

/// O-30: the refusal of `intent_id`'s drive the host refused with `reason` — a
/// [`super::PREFLIGHT_UNOBSERVED`] one followed by the adapter's own words
/// (`HostService::take_unobserved`): `PREFLIGHT_UNOBSERVED: market_snapshot: no observation …`.
fn refused_drive(host: &mut HostService, intent_id: &str, reason: &'static str) -> DriveRefusal {
    let reason = match host.take_unobserved(intent_id) {
        Some(why) if reason == super::PREFLIGHT_UNOBSERVED => format!("{reason}: {why}"),
        _ => reason.to_string(),
    };
    DriveRefusal {
        intent_id: intent_id.to_string(),
        reason,
    }
}

/// One reconcile the host accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reconciled {
    /// Account.
    pub account_id: String,
    /// Instrument.
    pub instrument_id: String,
    /// The observation's durable identity.
    pub observation_id: String,
}

/// A reconcile the host refused (`HostError::Contract`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReconcileRefusal {
    /// Account.
    pub account_id: String,
    /// Instrument.
    pub instrument_id: String,
    /// The host's reason.
    pub reason: String,
}

/// `serde` predicate: a count of zero is left out of the serialized report.
fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// What one [`ExecdDriver::tick`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DriverReport {
    /// The tape.
    pub feed: FeedAdvance,
    /// Intents `drive_queue` listed.
    pub queued: usize,
    /// Drives made.
    pub drives: usize,
    /// Drives that reached the venue's preflight — an intent on its way in.
    pub intents_driven: usize,
    /// Of those, drives that reached the venue's submission.
    pub submissions: usize,
    /// Drives that asked the venue to cancel (cancel attempts driven).
    pub cancels_driven: usize,
    /// Drives the host settled without asking the venue anything.
    pub settled: usize,
    /// Working orders the venue was asked about (progress polls).
    pub polls: usize,
    /// Of those, polls the venue answered with news (a fill, an expiry).
    pub polls_answered: usize,
    /// Orders of execd's book handed back to the venue (first tick only).
    pub restored_orders: usize,
    /// Fill events the venue answered with in this tick's drives.
    pub fills: usize,
    /// Shares those fills carry.
    pub filled_qty: i64,
    /// Drives the host refused.
    pub refused: Vec<DriveRefusal>,
    /// Listed intents left for a later tick (per-tick bound, outbox budget, or
    /// a restatement the outbox had no room for).
    pub deferred: usize,
    /// Reconciles the host accepted, in order.
    pub reconciled: Vec<Reconciled>,
    /// Reconciles the host refused.
    pub reconcile_refused: Vec<ReconcileRefusal>,
    /// Due reconciles left for a later tick (per-tick bound, outbox budget, or
    /// an intent of the pair still queued).
    pub reconcile_deferred: usize,
    /// Of those, left because execd's outbox had no room for the answer — the
    /// runtime acknowledging slower than execd answers. Left out of the
    /// serialized report when zero.
    #[serde(skip_serializing_if = "is_zero")]
    pub reconcile_deferred_outbox: usize,
    /// The demand-only pairs left out of the scope because their market is
    /// not in session ([`RECONCILE_PRE_OPEN_NS`]). Left out when zero.
    #[serde(skip_serializing_if = "is_zero")]
    pub reconcile_out_of_session: usize,
    /// Per accepted reconcile of a pair answered before: its market and the
    /// engine time since that pair's previous accepted answer, in
    /// nanoseconds — the revisit interval the summary takes p50/p95 of. Left
    /// out when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub revisits: Vec<(MarketId, i64)>,
    /// Due reconciles skipped because `now` is before the pair's last
    /// observation — a wall clock that stepped back. Truth is never restated
    /// with an older instant.
    pub reconcile_clock_skipped: usize,
    /// Pairs in the reconcile scope at this tick (module doc, "The reconcile
    /// scope"), due or not.
    pub reconcile_scope: usize,
    /// Of the reconciles accepted, those made on a new intent's request.
    pub reconcile_requested: usize,
    /// Why the runner's HOT demand could not be followed at this tick — the
    /// last demand read is followed meanwhile. Stated by the composition that
    /// reads it (`ShadowExecd`), never by the driver.
    pub demand_fault: Option<String>,
    /// What each paper venue did this tick, in account order.
    pub paper: Vec<PaperTickReport>,
    /// What each live venue did this tick, in account order (the paper venue's
    /// report shape: rows for notices). Left out when empty, so a report of an
    /// execd without live venues reads byte for byte as before.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub live: Vec<PaperTickReport>,
    /// What the live venues' backup stops did this tick. Left out when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub backup_stops: Vec<BackupOutcome>,
    /// Accounts isolated because no venue books them, `account: why` (module
    /// doc, "Accounts no venue books"). The tick went on without them.
    pub isolated: Vec<String>,
    /// The driver's own faults this tick: a kill switch that does not read
    /// (`KILL_SOURCE_UNREADABLE: why`, `kill_source.rs`) — its new-risk
    /// orders held, every other order driven as under a kill. The tick went
    /// on. Left out of the serialized report when empty, so a fault-free
    /// report reads byte for byte as before the field.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub faults: Vec<String>,
    /// O-30: the broker orders that add no risk held unsent past [`EXITS_HELD_AFTER_NS`] —
    /// refused or deferred on every tick since ([`ExecdDriver::tick`]); left out while none is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exits_held: Option<crate::service::ExitsHeld>,
}

/// What one paper venue did in one tick.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PaperTickReport {
    /// The account.
    pub account_id: String,
    /// Drives through `drive_broker_execution`.
    pub drives: usize,
    /// Broker events (notice fills, refusals) execd took.
    pub events_applied: usize,
    /// Broker events left untaken, with why (a reducer refusal, an order
    /// execd does not hold) — never applied half-way.
    pub events_refused: Vec<String>,
    /// Notices of orders the venue does not know (kept as evidence).
    pub orphans: usize,
    /// Repeated fill notices dropped (the same fill, delivered again).
    pub duplicates: usize,
    /// Notices the venue could not use, with why.
    pub anomalies: Vec<String>,
    /// Ambiguous sends resolved from a unique broker match.
    pub unknown_resolved: usize,
    /// Ambiguous sends still waiting for evidence.
    pub unknown_pending: usize,
    /// Ambiguous sends handed to an operator, with why.
    pub unknown_manual: Vec<String>,
    /// Working orders restated from the broker's daily-order row (a notice
    /// gap, held fills, a `DAY` order's end).
    pub rows_resolved: usize,
    /// Working orders still waiting for their broker row.
    pub rows_waiting: usize,
    /// Working orders held in `UNKNOWN_RECOVERY` because their broker row
    /// never came, with why.
    pub held_unknown: Vec<String>,
    /// A broker cash observation was sent to the runtime.
    pub cash_published: bool,
    /// The venue's own faults this tick (an account answer it could not
    /// state, a cash observation execd refused): the venue is degraded, the
    /// tick went on.
    pub faults: Vec<String>,
    /// Sealed BUYs restated with the broker's average their lots wait for
    /// (`HostService::restate_sealed_average`). Left out when zero.
    #[serde(skip_serializing_if = "is_zero")]
    pub sealed_priced: usize,
    /// Sealed BUYs no broker answer prices, with why — said when the reason
    /// is new (`KisPaperVenue::note_sealed_unpriced`). Left out when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sealed_unpriced: Vec<String>,
}

impl PaperTickReport {
    /// Whether the venue did or met something an operator must be able to
    /// read back: a broker event taken or left (with why), a notice it could
    /// not use, an orphan or a repeat, an ambiguous send resolved or handed
    /// over, a working order restated from its row or held, a fault. Waiting
    /// (`rows_waiting`, `unknown_pending`) is routine and is not. On
    /// 2026-10-21 none of these reached the log: the first paper order's
    /// notices produced no fill and nothing said whether one was refused or
    /// unusable.
    pub fn acted(&self) -> bool {
        self.events_applied > 0
            || !self.events_refused.is_empty()
            || self.orphans > 0
            || self.duplicates > 0
            || !self.anomalies.is_empty()
            || self.unknown_resolved > 0
            || !self.unknown_manual.is_empty()
            || self.rows_resolved > 0
            || !self.held_unknown.is_empty()
            || !self.faults.is_empty()
            || self.sealed_priced > 0
            || !self.sealed_unpriced.is_empty()
    }
}

impl DriverReport {
    /// Whether any truth was handed back this tick.
    pub fn reconcile_run(&self) -> bool {
        !self.reconciled.is_empty()
    }

    /// Points the feed handed the venue.
    pub fn points_admitted(&self) -> usize {
        self.feed.points_admitted
    }

    /// Points the feed handed the venue without impact hints: a market order
    /// fills nothing at them and waits.
    pub fn hints_missing(&self) -> usize {
        self.feed.hints_missing
    }
}

/// One known `(account, instrument)`.
#[derive(Debug)]
struct Pair {
    instrument: InstrumentId,
    /// Watched outright ([`ExecdDriver::watch`]): in the reconcile scope
    /// whatever the book and the demand say.
    standing: bool,
    /// Engine monotonic instant of the last accepted reconcile.
    reconciled_mono_ns: Option<i64>,
    /// Wall instant the last accepted observation described, and how many had
    /// already described that same instant before it.
    observed: Option<(i64, u32)>,
    /// Something moved this pair's truth and it has not been restated since.
    dirty: bool,
}

impl Pair {
    fn new(instrument: InstrumentId) -> Pair {
        Pair {
            instrument,
            standing: false,
            reconciled_mono_ns: None,
            observed: None,
            dirty: false,
        }
    }

    fn due(&self, now: Time) -> bool {
        self.dirty
            || self
                .reconciled_mono_ns
                .is_none_or(|at| now.monotonic_ns.saturating_sub(at) >= RECONCILE_INTERVAL_NS)
    }
}

/// What one drive asked of the venue.
#[derive(Debug, Default)]
struct Seen {
    /// Account and instrument of the order, when it is this venue's market.
    order: Option<(String, InstrumentId)>,
    preflight: bool,
    submitted: bool,
    cancelled: bool,
    polled: bool,
    /// The venue answered a poll with news.
    news: bool,
    fills: usize,
    filled_qty: i64,
}

impl Seen {
    fn count(&mut self, answer: &Result<Vec<OrderEvent>, String>) {
        let Ok(events) = answer else {
            return;
        };
        for event in events {
            if let OrderEvent::Fill { qty, .. } = event {
                self.fills += 1;
                self.filled_qty = self.filled_qty.saturating_add(qty.raw());
            }
        }
    }
}

/// One market's venue and the tape that feeds it.
struct Venue {
    adapter: ShadowExecutionAdapter,
    feed: ShadowMarketFeed,
    /// execd's orders of the venue's accounts were seated into its book (module doc,
    /// "Restart"); a venue put in by [`ExecdDriver::replace_venue`] is seated at the next tick,
    /// alone (module doc, "A market's next session"). Not a per-tick flag: `false` only from
    /// [`add_venue`] or [`ExecdDriver::replace_venue`] until the tick that seats it.
    seated: bool,
    /// Why the venue's last seating was refused and when it is tried again (module doc,
    /// "A venue that cannot be seated"); `None` while none was.
    seat_failure: Option<SeatFailure>,
}

/// A venue whose seating was refused ([`VENUE_SEAT_REFUSED`]): the refusal, how many in a row,
/// and the engine monotonic instant it is tried again at.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SeatFailure {
    cause: String,
    attempts: u32,
    retry_at_mono_ns: i64,
}

/// A venue whose seating was refused (module doc, "A venue that cannot be seated"; OVERHAUL-1103
/// R3 safety audit): said once per venue and cause among the tick's faults.
pub const VENUE_SEAT_REFUSED: &str = "VENUE_SEAT_REFUSED";
/// The first wait before a refused seating is tried again; doubled per refusal in a row up to
/// [`SEAT_RETRY_MAX_NS`].
pub const SEAT_RETRY_BASE_NS: i64 = 5_000_000_000;
/// The longest wait between two tries of a refused seating.
pub const SEAT_RETRY_MAX_NS: i64 = 300_000_000_000;

/// The wait after the `attempts`-th refusal in a row ([`SEAT_RETRY_BASE_NS`] doubled, capped).
pub fn seat_retry_ns(attempts: u32) -> i64 {
    let doublings = attempts.saturating_sub(1).min(16);
    SEAT_RETRY_BASE_NS
        .saturating_mul(1_i64 << doublings)
        .min(SEAT_RETRY_MAX_NS)
}

/// The Shadow venues of a driver, in market order, never empty, and the
/// market of every account they book (module doc).
struct Venues {
    venues: Vec<Venue>,
    accounts: BTreeMap<String, MarketId>,
}

impl Venues {
    /// The index of `market`'s Shadow venue, when the driver has one.
    fn of_market(&self, market: MarketId) -> Option<usize> {
        self.venues
            .iter()
            .position(|venue| venue.adapter.market() == market)
    }

    /// The index of the Shadow venue that books `account_id` — only an
    /// account a venue declared; any other has none (module doc).
    fn of_account(&self, account_id: &str) -> Option<usize> {
        let market = self.accounts.get(account_id)?;
        self.of_market(*market)
    }

    fn account_venue(&mut self, account_id: &str) -> Result<&mut Venue, String> {
        let index = self
            .of_account(account_id)
            .ok_or_else(|| format!("no shadow venue books account {account_id}"))?;
        Ok(&mut self.venues[index])
    }
}

/// One paper venue of a driver and its bookkeeping.
struct PaperSlot {
    venue: KisPaperVenue,
    /// execd's orders of the account were seated into the venue.
    seated: bool,
}

/// One live venue of a driver and its bookkeeping.
struct LiveSlot {
    venue: TossLiveVenue,
    /// execd's orders of the account were seated into the venue.
    seated: bool,
    /// The open lots its backup stops protect, as last handed in
    /// ([`ExecdDriver::set_live_protection`]); `None` before any.
    protection: Option<Vec<LiveLotProtection>>,
    /// The venue's status at its last tick.
    status: Option<LiveVenueStatus>,
}

/// Where an account's calls go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// The Shadow venue at this index.
    Shadow(usize),
    /// The paper venue at this index.
    Paper(usize),
    /// The live venue at this index.
    Live(usize),
}

/// The venues as the chain sees them during one drive: every call is
/// forwarded unchanged to the venue of the order's market, and what was
/// asked is noted.
struct Probe<'a> {
    venues: &'a mut Venues,
    seen: Seen,
}

impl ExecutionAdapter for Probe<'_> {
    fn preflight(
        &mut self,
        handoff: &IntentHandoff,
        now_ns: i64,
    ) -> Result<PreflightInput, String> {
        self.seen.preflight = true;
        // By the account, never by the market: an account no Shadow venue
        // books has no venue (module doc).
        let index = self
            .venues
            .of_account(handoff.order.account_id())
            .ok_or_else(|| {
                format!(
                    "no shadow venue books account {}",
                    handoff.order.account_id()
                )
            })?;
        self.seen.order = Some((
            handoff.order.account_id().to_owned(),
            handoff.order.instrument_id().clone(),
        ));
        self.venues.venues[index].adapter.preflight(handoff, now_ns)
    }

    fn build_payload(&mut self, order: &OrderIntent) -> Result<Value, String> {
        self.venues
            .account_venue(order.account_id())?
            .adapter
            .build_payload(order)
    }

    fn simulate(&mut self, order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        self.seen.submitted = true;
        let answer = self
            .venues
            .account_venue(order.intent().account_id())
            .and_then(|venue| venue.adapter.simulate(order));
        self.seen.count(&answer);
        answer
    }

    fn cancel(&mut self, order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        self.seen.cancelled = true;
        self.seen.order.get_or_insert_with(|| {
            (
                order.intent().account_id().to_owned(),
                order.intent().instrument_id().clone(),
            )
        });
        let answer = self
            .venues
            .account_venue(order.intent().account_id())
            .and_then(|venue| venue.adapter.cancel(order));
        self.seen.count(&answer);
        answer
    }

    fn progress(&mut self, order: &OrderRecord, now_ns: i64) -> Result<Vec<OrderEvent>, String> {
        self.seen.polled = true;
        self.seen.order.get_or_insert_with(|| {
            (
                order.intent().account_id().to_owned(),
                order.intent().instrument_id().clone(),
            )
        });
        let answer = self
            .venues
            .account_venue(order.intent().account_id())
            .and_then(|venue| venue.adapter.progress(order, now_ns));
        self.seen.news = answer.as_ref().is_ok_and(|events| !events.is_empty());
        self.seen.count(&answer);
        answer
    }
}

/// The durable name of the venue's answer for one pair at one instant.
///
/// The venue numbers its answers per process (`shadow-obs:…:0001` again after
/// every restart), while execd keys an observation's receipt by its id for the
/// life of the file and fences on the same id with different content. The
/// instant the answer describes, and how many answers this driver already gave
/// the pair at that instant, are what make it unique: the driver never answers
/// for an instant older than the last one it used
/// ([`DriverReport::reconcile_clock_skipped`]).
fn observation_id(
    account_id: &str,
    instrument: &InstrumentId,
    observed_at_ns: i64,
    index: u32,
) -> String {
    format!(
        "shadow-reconcile:{account_id}:{}:{observed_at_ns}:{index}",
        instrument.as_str()
    )
}

/// Adds `venue` and its tape `feed` to `venues`, opening every account of
/// `accounts` in its book ([`ExecdDriver::with_venue`]).
fn add_venue(
    venues: &mut Venues,
    mut venue: ShadowExecutionAdapter,
    feed: ShadowMarketFeed,
    accounts: &ShadowAccountConfig,
) -> Result<(), DriverError> {
    let market = venue.market();
    let refuse = |reason: String| DomainError::InvalidField {
        field: "shadow_venue".to_string(),
        reason,
    };
    if feed.market() != market {
        return Err(refuse(format!(
            "a {} tape cannot feed a {} venue",
            feed.market().code(),
            market.code()
        ))
        .into());
    }
    if venues
        .venues
        .iter()
        .any(|held| held.adapter.market() == market)
    {
        return Err(refuse(format!("two {} venues", market.code())).into());
    }
    for (account_id, initial_cash) in accounts.accounts() {
        if venues.accounts.contains_key(account_id) {
            return Err(refuse(format!("{account_id} is booked by two venues")).into());
        }
        venue.open_account(account_id, initial_cash)?;
    }
    for (account_id, _) in accounts.accounts() {
        venues.accounts.insert(account_id.to_string(), market);
    }
    let at = venues
        .venues
        .partition_point(|held| held.adapter.market().code() < market.code());
    venues.venues.insert(
        at,
        Venue {
            adapter: venue,
            feed,
            seated: false,
            seat_failure: None,
        },
    );
    Ok(())
}

/// The execd loop body for the Shadow venues, one per market.
pub struct ExecdDriver {
    venues: Venues,
    /// The paper venues, in account order (module doc).
    papers: Vec<PaperSlot>,
    /// The live venues, in account order (module doc, "Live venues").
    lives: Vec<LiveSlot>,
    pairs: BTreeMap<(String, String), Pair>,
    /// The runner's HOT demand, as pairs ([`ExecdDriver::set_demand`]).
    demand: BTreeSet<(String, String)>,
    /// Each demand pair's tier ([`ExecdDriver::set_demand_tiered`]); a pair
    /// of [`ExecdDriver::set_demand`] is [`ReconcileTier::Rest`].
    demand_tiers: BTreeMap<(String, String), ReconcileTier>,
    /// Each market's regular session as its venue's calendar states it,
    /// `(open, close)` Unix ns ([`ExecdDriver::set_session`]); a market with
    /// none stated is in session.
    sessions: BTreeMap<&'static str, (i64, i64)>,
    /// Account and instrument of every order the probe saw, by intent.
    orders: BTreeMap<String, (String, String)>,
    /// Per market (its code), the last pair of [`ReconcileTier::Rest`] the
    /// due pass reconciled; the next pass starts after it.
    cursors: BTreeMap<&'static str, (String, String)>,
    restored: bool,
    /// Accounts no venue books that execd's book holds orders of, with why
    /// (module doc, "Accounts no venue books").
    isolated: BTreeMap<String, String>,
    /// Each paper account's lot revisions, and the execution event sequence
    /// they were read at.
    lot_cache: BTreeMap<String, (i64, BTreeMap<stock_execution::LotId, u64>)>,
    /// The kill source the venues' preflights read
    /// ([`ExecdDriver::set_kill_source`]); its unreadable reason is stated
    /// among each tick's faults.
    kills: Arc<dyn KillSource>,
    /// The declared paper accounts whose venue execd did not open, with the
    /// code and reason it is disabled for (T2.3,
    /// [`ExecdDriver::note_paper_disabled`]): a new order of one is refused by
    /// that name, never a silent contract error.
    disabled_papers: BTreeMap<String, (&'static str, String)>,
    /// O-30: since when (engine monotonic ns) each queued broker order that adds no risk has
    /// been refused [`super::PREFLIGHT_UNOBSERVED`] without a break — past
    /// [`UNOBSERVED_ESCALATE_AFTER_NS`] it is handed to an operator with the adapter's words
    /// (`ExecdDriver::note_unobserved`). An intent leaves it once it is driven past preflight
    /// or leaves the queue.
    unobserved: BTreeMap<String, i64>,
    /// O-30: since when (engine monotonic ns, Unix ns) each queued broker order that adds no
    /// risk has gone unsent — refused or deferred on every tick — and why, the last tick
    /// ([`DriverReport::exits_held`]). An intent leaves it the tick it is driven without a
    /// refusal, or once it leaves the queue.
    held: BTreeMap<String, Held>,
}

/// O-30: one broker order that adds no risk going unsent ([`ExecdDriver::tick`]).
#[derive(Clone, Debug)]
struct Held {
    /// Its first unsent tick in a row, engine monotonic ns.
    since_mono_ns: i64,
    /// The same instant, Unix ns.
    since_unix_ns: i64,
    /// Why, the last tick.
    why: String,
    /// Its instrument.
    instrument: String,
}

/// O-30: how long a broker order that adds no risk may go unsent, refused or deferred tick
/// after tick, before the desk's system status and `execd.exits_held` say so — the same minute
/// as [`UNOBSERVED_ESCALATE_AFTER_NS`].
pub const EXITS_HELD_AFTER_NS: i64 = 60_000_000_000;

/// The reason an order held only for want of the tick's one send is stated under.
pub const EXIT_DEFERRED: &str = "DEFERRED: the tick's one paper send went to another order";

/// O-30: how long an order that adds no risk may be refused for an unobservable market before
/// an operator is told, with the adapter's words (the venue's `manual_intervention`, execd's
/// `execd.paper_manual_intervention` alert): one minute — a name registered by its own order
/// has its first tape point within seconds of a print, while US LXP's adverse-disclosure exit
/// was refused 145,088 times over 6.5 hours of 11-03 and no one heard.
pub const UNOBSERVED_ESCALATE_AFTER_NS: i64 = 60_000_000_000;

/// A broker that takes nothing (T2.3 · T2.4): every order it is asked to admit
/// is refused with `deny`, which the chain records as the order's
/// `PreflightDenied` before anything could leave — the named refusal of an
/// order whose venue is not opened, or whose protective carve-out has no
/// holding evidence. Nothing is ever sent or cancelled through it.
struct RefusingBroker {
    venue: stock_execution::BrokerVenue,
    deny: super::VenueDeny,
}

impl super::BrokerAdapter for RefusingBroker {
    fn venue(&self) -> stock_execution::BrokerVenue {
        self.venue
    }

    fn admit(
        &self,
        _order: &OrderIntent,
        _purpose: stock_position::Purpose,
    ) -> std::result::Result<(), super::VenueDeny> {
        Err(self.deny.clone())
    }

    fn payload(&mut self, _order: &OrderIntent) -> std::result::Result<Value, String> {
        Err(self.deny.detail.clone())
    }

    fn submit(&mut self, _order: &OrderIntent, _now_ns: i64) -> super::BrokerSubmitOutcome {
        super::BrokerSubmitOutcome::NotSent {
            reason: self.deny.detail.clone(),
        }
    }

    fn cancel(&mut self, _record: &OrderRecord, _now_ns: i64) -> super::BrokerCancelOutcome {
        super::BrokerCancelOutcome::NotSent {
            reason: self.deny.detail.clone(),
        }
    }
}

/// T2.4: why a protective sell of a live account whose ON does not hold has no
/// holding evidence — no fill of execd's own live orders on the pair (a reset
/// `state\live-execd` keeps none), and no fresh broker holding of the account
/// bounded by the runtime's protection lots. Refused by this name, an operator
/// told; the runtime re-issues it after its backoff, and once the venue's
/// holdings answer is fresh it goes.
pub const LIVE_HOLDING_UNPROVEN: &str = "LIVE_HOLDING_UNPROVEN";

/// T2.4 (STAGE-BOUNDARIES §9-2: OFF stops new risk, never a held lot's
/// protection): the approval `order` is driven under when its account's ON does
/// not hold, from the venue's own broker observation. A sell that adds no risk,
/// not yet sent, on a pair execd's own live orders never filled
/// (`own_filled` false — a reset execd state) carries the broker's holding of
/// the pair as the carve-out's open quantity: the venue's holdings answer
/// received within `valid_for_ns` of `now_ns` (`TossLiveVenue::broker_held`),
/// bounded by the runtime's protection lots of the pair (`protection`) —
/// `min(broker, lots)`. Missing or stale, or nothing held, it is refused
/// [`LIVE_HOLDING_UNPROVEN`]. Anything else — the ON holding, an order adding
/// risk, one already sent, a pair whose own fills speak (the chain's
/// `live_open`) — goes on `approval` unchanged; the kill (check 1) and every
/// other check judge it as before.
///
/// # Errors
///
/// The named refusal.
#[allow(clippy::too_many_arguments)]
pub fn live_holding_evidence(
    venue: &TossLiveVenue,
    protection: Option<&[LiveLotProtection]>,
    order: &OrderIntent,
    purpose: stock_position::Purpose,
    unsent: bool,
    own_filled: bool,
    approval: stock_execution::ApprovalEvidence,
    now_ns: i64,
    valid_for_ns: i64,
) -> std::result::Result<stock_execution::ApprovalEvidence, super::VenueDeny> {
    let adds_risk = order.side() == stock_position::Side::Buy || purpose.is_new_risk();
    if approval.is_complete() || adds_risk || !unsent || own_filled {
        return Ok(approval);
    }
    let scale = order.qty().scale();
    let instrument = order.instrument_id();
    let broker = venue.broker_held(instrument, scale, now_ns, valid_for_ns);
    let lots: Option<i64> = protection.map(|lots| {
        lots.iter()
            .filter(|lot| lot.instrument == *instrument && lot.qty.scale() == scale)
            .map(|lot| lot.qty.raw())
            .sum()
    });
    match (broker, lots) {
        (Some((broker, _)), Some(lots)) if broker.raw().min(lots) > 0 => {
            let held = stock_domain::numeric::Qty::new(broker.raw().min(lots), scale).map_err(
                |error| super::VenueDeny::new(LIVE_HOLDING_UNPROVEN, error.to_string(), true),
            )?;
            Ok(approval.with_live_open_qty(held))
        }
        (broker, lots) => Err(super::VenueDeny::new(
            LIVE_HOLDING_UNPROVEN,
            format!(
                "the protective SELL of {} on {} goes while the account is OFF only on a holding \
                 it proves: execd's own live orders never filled on the pair, the broker's \
                 holdings answer is {} and the runtime's protection lots hold {} - nothing is \
                 sent; it goes once the broker answers fresh",
                order.intent_id(),
                instrument.as_str(),
                broker.map_or_else(
                    || "missing or stale".to_string(),
                    |(qty, at)| format!("{} share(s) as of {at} ns", qty.raw())
                ),
                lots.map_or_else(|| "not read yet".to_string(), |lots| lots.to_string())
            ),
            true,
        )),
    }
}

impl ExecdDriver {
    /// A driver over `venue`, whose tape `feed` produces and whose book opens
    /// every account `accounts` declares. The feed's market is the venue's.
    ///
    /// # Errors
    ///
    /// [`DriverError::Venue`] when the feed is another market's, or the venue
    /// already booked one of the accounts with other cash.
    pub fn new(
        venue: ShadowExecutionAdapter,
        feed: ShadowMarketFeed,
        accounts: &ShadowAccountConfig,
    ) -> Result<ExecdDriver, DriverError> {
        let mut venues = Venues {
            venues: Vec::new(),
            accounts: BTreeMap::new(),
        };
        add_venue(&mut venues, venue, feed, accounts)?;
        Ok(ExecdDriver {
            venues,
            papers: Vec::new(),
            lives: Vec::new(),
            pairs: BTreeMap::new(),
            demand: BTreeSet::new(),
            demand_tiers: BTreeMap::new(),
            sessions: BTreeMap::new(),
            orders: BTreeMap::new(),
            cursors: BTreeMap::new(),
            restored: false,
            isolated: BTreeMap::new(),
            lot_cache: BTreeMap::new(),
            kills: Arc::new(super::NoKillSource),
            disabled_papers: BTreeMap::new(),
            unobserved: BTreeMap::new(),
            held: BTreeMap::new(),
        })
    }

    /// T2.3: `account` is a declared paper account whose venue execd did not
    /// open, for `code` (`PaperVenueStatus::disabled`'s): its new orders —
    /// the runtime's protective sells of a lot it still holds above all — are
    /// refused with `code` and `detail` ([`RefusingBroker`]), each recorded as
    /// the order's `PreflightDenied`, so the runtime's re-issue backoff holds
    /// them and nothing is silent.
    pub fn note_paper_disabled(&mut self, account: &str, code: &'static str, detail: &str) {
        self.disabled_papers
            .insert(account.to_string(), (code, detail.to_string()));
    }

    /// The paper accounts noted disabled, with their codes and reasons.
    pub fn disabled_papers(&self) -> &BTreeMap<String, (&'static str, String)> {
        &self.disabled_papers
    }

    /// The accounts isolated because no venue books them, with why (module
    /// doc, "Accounts no venue books").
    pub fn isolated(&self) -> &BTreeMap<String, String> {
        &self.isolated
    }

    /// Isolates `account`: its orders are neither seated nor driven, the
    /// reason is kept (the first, a working order's above all) for the report
    /// and an operator.
    fn isolate(&mut self, account: &str, reason: &str) {
        let held = self.isolated.entry(account.to_string()).or_default();
        if held.is_empty() || reason == ISOLATED_WORKING {
            *held = reason.to_string();
        }
    }

    /// What `intent_id` asks of a paper venue this tick, when its account is
    /// a paper account: whether the drive may send (an order not yet sent, a
    /// cancel to send), and whether it is new risk.
    fn paper_drive(
        &self,
        host: &HostService,
        intent_id: &str,
    ) -> Result<Option<PaperDrive>, DriverError> {
        let account = match self.orders.get(intent_id) {
            Some((account, _)) => account.clone(),
            None => match host.execution_pair(intent_id)? {
                Some((account, _)) => account,
                None => return Ok(None),
            },
        };
        if !matches!(self.route(&account), Some(Route::Paper(_) | Route::Live(_))) {
            return Ok(None);
        }
        let Some(order) = host.execution_order(intent_id)? else {
            return Ok(None);
        };
        Ok(Some(PaperDrive {
            // An order in UNKNOWN_RECOVERY may send its one cancel (SB-50-CXL).
            may_send: matches!(
                order.record.state(),
                OrderState::Intent
                    | OrderState::Preflight
                    | OrderState::PendingCancel
                    | OrderState::UnknownRecovery
            ),
            new_risk: order.handoff.plan.purpose.is_new_risk(),
        }))
    }

    /// The driver with another market's venue: `venue`, its tape `feed`, its
    /// book opening every account `accounts` declares (module doc, "One venue
    /// per market").
    ///
    /// # Errors
    ///
    /// [`DriverError::Venue`] when the driver already has a venue of that
    /// market, the feed is another market's, an account is already booked by
    /// another venue, or the venue already booked one of the accounts with
    /// other cash.
    pub fn with_venue(
        mut self,
        venue: ShadowExecutionAdapter,
        feed: ShadowMarketFeed,
        accounts: &ShadowAccountConfig,
    ) -> Result<ExecdDriver, DriverError> {
        if accounts.accounts().any(|(account_id, _)| {
            self.paper_index(account_id).is_some() || self.live_index(account_id).is_some()
        }) {
            return Err(DomainError::InvalidField {
                field: "shadow_venue".to_string(),
                reason: "an account is already a paper or live venue's".to_string(),
            }
            .into());
        }
        add_venue(&mut self.venues, venue, feed, accounts)?;
        Ok(self)
    }

    /// Hands every Shadow venue the source its check 1 reads each account's
    /// kill switch from (`execution::RuntimeKillReader` in execd: the runtime's
    /// own rows, read through). A paper venue's preflight is priced on its
    /// market's Shadow venue and reads the same source under the paper
    /// account's own label — one account's kill never holds another's order.
    pub fn set_kill_source(&mut self, kills: &Arc<dyn KillSource>) {
        for venue in &mut self.venues.venues {
            venue.adapter.set_kill_source(Arc::clone(kills));
        }
        // Safety audit 3 MED-3: every live venue's kill sweep reads it too.
        for slot in &mut self.lives {
            slot.venue.set_kill_source(Arc::clone(kills));
        }
        self.kills = Arc::clone(kills);
    }

    /// Puts a new session's Shadow venue — `adapter`, `feed`, `accounts` — in place of its
    /// market's (module doc, "A market's next session"; OVERHAUL-1103 R3): the market's old book
    /// and tape go, the new venue opens the same accounts, takes the kill source, has every
    /// instrument of its market's pairs registered with its feed, and is seated at the next tick
    /// from execd's book — its accounts' orders only. Nothing else moves: every other market's
    /// venue keeps its book, its tape and its seating, every paper and live venue its slot, and
    /// the pairs, demand, sessions, orders and kill source stay.
    ///
    /// Refused while the old venue's book holds an order that is not terminal — working, or in
    /// unknown recovery ([`ShadowExecutionAdapter::open_orders`]): it would be priced again on
    /// the new session's tape (`ShadowExecd::roll` holds the roll while one works,
    /// `Rollover::Held`; this is the venue's own word on it). Its sealed orders are seated with
    /// their recorded fills, so the account book (cash, shares, lots) is the old venue's.
    ///
    /// # Errors
    ///
    /// [`DriverError::Venue`] when the driver has no venue of the market, the feed is another
    /// market's, `accounts` is not the account set the old venue booked (a new session books
    /// the same accounts), or the old venue's book holds an order that is not terminal — the
    /// old venue then stays.
    pub fn replace_venue(
        &mut self,
        mut adapter: ShadowExecutionAdapter,
        feed: ShadowMarketFeed,
        accounts: &ShadowAccountConfig,
    ) -> Result<(), DriverError> {
        let market = adapter.market();
        let refuse = |reason: String| DomainError::InvalidField {
            field: "shadow_venue".to_string(),
            reason,
        };
        if feed.market() != market {
            return Err(refuse(format!(
                "a {} tape cannot feed a {} venue",
                feed.market().code(),
                market.code()
            ))
            .into());
        }
        let Some(index) = self.venues.of_market(market) else {
            return Err(refuse(format!("no {} venue to replace", market.code())).into());
        };
        let booked: BTreeSet<&str> = self
            .venues
            .accounts
            .iter()
            .filter(|(_, held)| **held == market)
            .map(|(account, _)| account.as_str())
            .collect();
        let declared: BTreeSet<&str> = accounts.accounts().map(|(account, _)| account).collect();
        if booked != declared {
            return Err(refuse(format!(
                "the {} venue's next session books {declared:?}, the session it replaces {booked:?}",
                market.code()
            ))
            .into());
        }
        let open = self.venues.venues[index].adapter.open_orders();
        if !open.is_empty() {
            return Err(refuse(format!(
                "the {} venue still holds {} order(s) not terminal ({open:?}): its session is \
                 not replaced under them",
                market.code(),
                open.len()
            ))
            .into());
        }
        for (account_id, initial_cash) in accounts.accounts() {
            adapter.open_account(account_id, initial_cash)?;
        }
        adapter.set_kill_source(Arc::clone(&self.kills));
        let mut venue = Venue {
            adapter,
            feed,
            seated: false,
            seat_failure: None,
        };
        for ((account_id, _), pair) in &self.pairs {
            let tape = match self.route(account_id) {
                Some(Route::Shadow(at)) => Some(at),
                Some(Route::Paper(paper)) => self.tape_of(paper),
                Some(Route::Live(live)) => self.tape_of_live(live),
                None => None,
            };
            if tape == Some(index) {
                venue.feed.register(pair.instrument.clone());
            }
        }
        self.venues.venues[index] = venue;
        Ok(())
    }

    /// The driver with a paper venue (module doc): one broker account, in a
    /// market whose Shadow venue's tape prices its preflight.
    ///
    /// # Errors
    ///
    /// [`DriverError::Venue`] when the driver has no Shadow venue of the
    /// paper venue's market, or the account is already booked by a Shadow
    /// venue or another paper venue.
    pub fn with_paper_venue(mut self, venue: KisPaperVenue) -> Result<ExecdDriver, DriverError> {
        let refuse = |reason: String| DomainError::InvalidField {
            field: "paper_venue".to_string(),
            reason,
        };
        if self.venues.of_market(venue.market()).is_none() {
            return Err(refuse(format!(
                "a paper venue needs the {} Shadow tape for its preflight",
                venue.market().code()
            ))
            .into());
        }
        let account = venue.account_id().to_string();
        if self.venues.accounts.contains_key(&account)
            || self.paper_index(&account).is_some()
            || self.live_index(&account).is_some()
        {
            return Err(refuse(format!("{account} is booked by two venues")).into());
        }
        let at = self
            .papers
            .partition_point(|slot| slot.venue.account_id() < account.as_str());
        self.papers.insert(
            at,
            PaperSlot {
                venue,
                seated: false,
            },
        );
        Ok(self)
    }

    /// Takes the paper venues out (a session roll builds a new driver and
    /// hands them over with [`ExecdDriver::with_paper_venue`]: each holds its
    /// broker I/O, which must not be started twice).
    pub fn take_paper_venues(&mut self) -> Vec<KisPaperVenue> {
        std::mem::take(&mut self.papers)
            .into_iter()
            .map(|slot| slot.venue)
            .collect()
    }

    /// The paper venue of `account_id`, to declare symbols on it.
    pub fn paper_venue_mut(&mut self, account_id: &str) -> Option<&mut KisPaperVenue> {
        let index = self.paper_index(account_id)?;
        Some(&mut self.papers[index].venue)
    }

    /// Every paper venue's own readiness, in account order. Never part of the
    /// Shadow venue's (module doc).
    pub fn paper_status(&self, now: Time) -> Vec<PaperVenueStatus> {
        self.papers
            .iter()
            .map(|slot| slot.venue.status(now.unix_ns))
            .collect()
    }

    /// Whether a paper venue is in place.
    pub fn has_paper_venues(&self) -> bool {
        !self.papers.is_empty()
    }

    fn paper_index(&self, account_id: &str) -> Option<usize> {
        self.papers
            .iter()
            .position(|slot| slot.venue.account_id() == account_id)
    }

    /// The driver with a live venue (module doc, "Live venues"): one Toss
    /// account, in a market whose Shadow venue's tape prices its preflight.
    ///
    /// # Errors
    ///
    /// [`DriverError::Venue`] when the driver has no Shadow venue of the live
    /// venue's market, or the account is already booked by another venue.
    pub fn with_live_venue(mut self, mut venue: TossLiveVenue) -> Result<ExecdDriver, DriverError> {
        let refuse = |reason: String| DomainError::InvalidField {
            field: "live_venue".to_string(),
            reason,
        };
        if self.venues.of_market(venue.market()).is_none() {
            return Err(refuse(format!(
                "a live venue needs the {} Shadow tape for its preflight",
                venue.market().code()
            ))
            .into());
        }
        let account = venue.account_id().to_string();
        if self.venues.accounts.contains_key(&account)
            || self.paper_index(&account).is_some()
            || self.live_index(&account).is_some()
        {
            return Err(refuse(format!("{account} is booked by two venues")).into());
        }
        // Safety audit 3 MED-3: the kill source the driver already holds (a
        // later `set_kill_source` hands it the new one).
        venue.set_kill_source(Arc::clone(&self.kills));
        let at = self
            .lives
            .partition_point(|slot| slot.venue.account_id() < account.as_str());
        self.lives.insert(
            at,
            LiveSlot {
                venue,
                seated: false,
                protection: None,
                status: None,
            },
        );
        Ok(self)
    }

    /// Takes the live venues out (a session roll hands them to the new driver:
    /// each holds its broker I/O, which must not be started twice).
    pub fn take_live_venues(&mut self) -> Vec<TossLiveVenue> {
        std::mem::take(&mut self.lives)
            .into_iter()
            .map(|slot| slot.venue)
            .collect()
    }

    /// The live venue of `account_id`, to declare symbols on it.
    pub fn live_venue_mut(&mut self, account_id: &str) -> Option<&mut TossLiveVenue> {
        let index = self.live_index(account_id)?;
        Some(&mut self.lives[index].venue)
    }

    /// Every live venue's own readiness at its last tick, in account order
    /// (before its first tick: stated on an empty book).
    pub fn live_status(&self, now: Time) -> Vec<LiveVenueStatus> {
        self.lives
            .iter()
            .map(|slot| {
                slot.status
                    .clone()
                    .unwrap_or_else(|| slot.venue.status(&[], now.unix_ns))
            })
            .collect()
    }

    /// Whether a live venue is in place.
    pub fn has_live_venues(&self) -> bool {
        !self.lives.is_empty()
    }

    /// The live execd drains (re-audit 4): every live venue cancels its
    /// account's working `BUY`s first, from its next poll
    /// (`TossLiveVenue::begin_drain`); protective `SELL`s keep working.
    pub fn begin_live_drain(&mut self) {
        for slot in &mut self.lives {
            slot.venue.begin_drain();
        }
    }

    /// Hands `account_id`'s live venue the open lots its backup stops protect
    /// (the seam the runtime's lot state feeds — `toss_venue::live_protection_from_rows`
    /// over its `position_state` rows, or the composition's own producer).
    /// Returns whether a live venue books the account. Until it is called the
    /// venue places no backup stop and cancels none.
    pub fn set_live_protection(&mut self, account_id: &str, lots: Vec<LiveLotProtection>) -> bool {
        match self.live_index(account_id) {
            Some(index) => {
                self.lives[index].protection = Some(lots);
                true
            }
            None => false,
        }
    }

    /// Every live account's lots as last handed in
    /// ([`ExecdDriver::set_live_protection`]), in account order — what a
    /// session roll hands the new driver with the venues.
    pub fn live_protections(&self) -> Vec<(String, Vec<LiveLotProtection>)> {
        self.lives
            .iter()
            .filter_map(|slot| {
                slot.protection
                    .clone()
                    .map(|lots| (slot.venue.account_id().to_owned(), lots))
            })
            .collect()
    }

    fn live_index(&self, account_id: &str) -> Option<usize> {
        self.lives
            .iter()
            .position(|slot| slot.venue.account_id() == account_id)
    }

    /// Where `account_id`'s calls go, if anywhere (module doc).
    fn route(&self, account_id: &str) -> Option<Route> {
        if let Some(index) = self.venues.of_account(account_id) {
            return Some(Route::Shadow(index));
        }
        if let Some(index) = self.paper_index(account_id) {
            return Some(Route::Paper(index));
        }
        self.live_index(account_id).map(Route::Live)
    }

    /// The Shadow venue whose tape a paper venue prices on.
    fn tape_of(&self, paper: usize) -> Option<usize> {
        self.venues.of_market(self.papers[paper].venue.market())
    }

    /// The Shadow venue whose tape a live venue prices on.
    fn tape_of_live(&self, live: usize) -> Option<usize> {
        self.venues.of_market(self.lives[live].venue.market())
    }

    /// Watches `(account_id, instrument)` outright: it is registered
    /// ([`ExecdDriver::register`]) and its truth reconciled every interval from
    /// the next tick on, whether or not an order on it exists or the runner
    /// wants it. Returns whether the pair is new; an account no venue books
    /// (several venues, none of them its own) is not watched.
    pub fn watch(&mut self, account_id: &str, instrument: InstrumentId) -> bool {
        let key = (account_id.to_string(), instrument.as_str().to_string());
        let new = self.register(account_id, instrument);
        if let Some(pair) = self.pairs.get_mut(&key) {
            pair.standing = true;
        }
        new
    }

    /// Registers `(account_id, instrument)`: its tape is fed from the next
    /// tick on, and its truth is reconciled while it is in the reconcile scope
    /// (module doc). Returns whether the pair is new; an account no venue
    /// books (several venues, none of them its own) is not registered.
    pub fn register(&mut self, account_id: &str, instrument: InstrumentId) -> bool {
        // A paper or live account's tape is its market's Shadow tape.
        let tape = match self.route(account_id) {
            Some(Route::Shadow(index)) => index,
            Some(Route::Paper(paper)) => match self.tape_of(paper) {
                Some(index) => index,
                None => return false,
            },
            Some(Route::Live(live)) => match self.tape_of_live(live) {
                Some(index) => index,
                None => return false,
            },
            None => return false,
        };
        self.venues.venues[tape].feed.register(instrument.clone());
        let key = (account_id.to_string(), instrument.as_str().to_string());
        if self.pairs.contains_key(&key) {
            return false;
        }
        self.pairs.insert(key, Pair::new(instrument));
        true
    }

    /// Replaces the runner's HOT demand with `pairs`: each is registered and
    /// in the reconcile scope until a later demand leaves it out. A pair of
    /// an account no venue books is left out. Returns how many pairs the
    /// demand holds.
    pub fn set_demand(&mut self, pairs: impl IntoIterator<Item = (String, InstrumentId)>) -> usize {
        self.set_demand_tiered(
            pairs
                .into_iter()
                .map(|(account_id, instrument)| (account_id, instrument, ReconcileTier::Rest)),
        )
    }

    /// [`ExecdDriver::set_demand`] with each pair's tier (lead 46 2026-10-13
    /// B (1)): a pair named twice keeps its first tier in order, the lower.
    pub fn set_demand_tiered(
        &mut self,
        pairs: impl IntoIterator<Item = (String, InstrumentId, ReconcileTier)>,
    ) -> usize {
        let mut demand = BTreeSet::new();
        let mut tiers: BTreeMap<(String, String), ReconcileTier> = BTreeMap::new();
        for (account_id, instrument, tier) in pairs {
            if self.route(&account_id).is_none() {
                continue;
            }
            let key = (account_id.clone(), instrument.as_str().to_string());
            self.register(&account_id, instrument);
            demand.insert(key.clone());
            tiers
                .entry(key)
                .and_modify(|held| *held = (*held).min(tier))
                .or_insert(tier);
        }
        self.demand = demand;
        self.demand_tiers = tiers;
        self.demand.len()
    }

    /// The demand pairs with their tiers, as the driver follows them.
    pub fn demand_tiers(&self) -> &BTreeMap<(String, String), ReconcileTier> {
        &self.demand_tiers
    }

    /// States `market`'s regular session, `open_ns` to `close_ns` (Unix ns):
    /// a pair only the runner's demand names is in the reconcile scope from
    /// [`RECONCILE_PRE_OPEN_NS`] before the open until the close (lead 46
    /// 2026-10-13 B (4)). A pair the venue's book trades, one something moved
    /// and one watched outright stay in scope whatever the hour.
    pub fn set_session(&mut self, market: MarketId, open_ns: i64, close_ns: i64) {
        self.sessions.insert(market.code(), (open_ns, close_ns));
    }

    /// The market of `account_id`: its Shadow venue's, else its paper or
    /// live venue's.
    fn market_of(&self, account_id: &str) -> Option<MarketId> {
        self.venues
            .accounts
            .get(account_id)
            .copied()
            .or_else(|| {
                self.paper_index(account_id)
                    .map(|index| self.papers[index].venue.market())
            })
            .or_else(|| {
                self.live_index(account_id)
                    .map(|index| self.lives[index].venue.market())
            })
    }

    /// Whether `market` is in session at `unix_ns` for the reconcile scope.
    fn in_session(&self, market: Option<MarketId>, unix_ns: i64) -> bool {
        market
            .and_then(|market| self.sessions.get(market.code()))
            .is_none_or(|&(open, close)| {
                unix_ns >= open.saturating_sub(RECONCILE_PRE_OPEN_NS) && unix_ns < close
            })
    }

    /// The runner's HOT demand the driver follows, as `(account, instrument)`.
    pub fn demand(&self) -> &BTreeSet<(String, String)> {
        &self.demand
    }

    /// Every known pair, in reconcile order.
    pub fn watched(&self) -> Vec<(String, InstrumentId)> {
        self.pairs
            .iter()
            .map(|((account, _), pair)| (account.clone(), pair.instrument.clone()))
            .collect()
    }

    /// The pairs watched outright ([`ExecdDriver::watch`]), in reconcile order.
    pub fn standing(&self) -> Vec<(String, InstrumentId)> {
        self.pairs
            .iter()
            .filter(|(_, pair)| pair.standing)
            .map(|((account, _), pair)| (account.clone(), pair.instrument.clone()))
            .collect()
    }

    /// The reconcile scope now (module doc, "The reconcile scope"): the pairs
    /// the venues' books trade, the pairs something moved, the demand and the
    /// pairs watched outright — each a known pair.
    pub fn reconcile_scope(&self) -> BTreeSet<(String, String)> {
        self.tiered_scope(None).0.into_keys().collect()
    }

    /// The reconcile scope with each pair's tier (lower first): the venues'
    /// books and the pairs something moved are [`ReconcileTier::Held`], a pair
    /// watched outright [`ReconcileTier::Ready`], a demand pair its demand's
    /// tier, the lowest of what names it. At `unix_ns`, a pair only the demand
    /// names whose market is not in session ([`ExecdDriver::set_session`]) is
    /// left out, and counted. `None`: every market in session.
    fn tiered_scope(
        &self,
        unix_ns: Option<i64>,
    ) -> (BTreeMap<(String, String), ReconcileTier>, usize) {
        fn name(
            scope: &mut BTreeMap<(String, String), ReconcileTier>,
            key: (String, String),
            tier: ReconcileTier,
        ) {
            scope
                .entry(key)
                .and_modify(|held| *held = (*held).min(tier))
                .or_insert(tier);
        }
        let mut scope: BTreeMap<(String, String), ReconcileTier> = BTreeMap::new();
        let mut out_of_session = 0;
        for (key, pair) in &self.pairs {
            if pair.dirty {
                name(&mut scope, key.clone(), ReconcileTier::Held);
            }
            if pair.standing {
                name(&mut scope, key.clone(), ReconcileTier::Ready);
            }
        }
        let booked = self
            .venues
            .venues
            .iter()
            .flat_map(|venue| venue.adapter.booked_pairs())
            .chain(
                self.papers
                    .iter()
                    .flat_map(|slot| slot.venue.booked_pairs()),
            )
            .chain(self.lives.iter().flat_map(|slot| slot.venue.booked_pairs()))
            .filter(|key| self.pairs.contains_key(key))
            .collect::<Vec<_>>();
        for key in booked {
            name(&mut scope, key, ReconcileTier::Held);
        }
        for key in &self.demand {
            if !self.pairs.contains_key(key) {
                continue;
            }
            let tier = self
                .demand_tiers
                .get(key)
                .copied()
                .unwrap_or(ReconcileTier::Rest);
            if let Some(unix_ns) = unix_ns
                && !scope.contains_key(key)
                && !self.in_session(self.market_of(&key.0), unix_ns)
            {
                out_of_session += 1;
                continue;
            }
            name(&mut scope, key.clone(), tier);
        }
        (scope, out_of_session)
    }

    /// The venue — of a driver of several, the first in market order.
    pub fn venue(&self) -> &ShadowExecutionAdapter {
        &self.venues.venues[0].adapter
    }

    /// The venue, to hand it symbols or the kill latch — of a driver of
    /// several, the first in market order ([`ExecdDriver::venues_mut`]).
    pub fn venue_mut(&mut self) -> &mut ShadowExecutionAdapter {
        &mut self.venues.venues[0].adapter
    }

    /// The feed — of a driver of several, the first in market order.
    pub fn feed(&self) -> &ShadowMarketFeed {
        &self.venues.venues[0].feed
    }

    /// The venue of `market`, when the driver has one.
    pub fn venue_of(&self, market: MarketId) -> Option<&ShadowExecutionAdapter> {
        self.venues
            .venues
            .iter()
            .find(|venue| venue.adapter.market() == market)
            .map(|venue| &venue.adapter)
    }

    /// The feed of `market`, when the driver has one.
    pub fn feed_of(&self, market: MarketId) -> Option<&ShadowMarketFeed> {
        self.venues
            .venues
            .iter()
            .find(|venue| venue.feed.market() == market)
            .map(|venue| &venue.feed)
    }

    /// Every venue, in market order — to hand each the kill latch.
    pub fn venues_mut(&mut self) -> impl Iterator<Item = &mut ShadowExecutionAdapter> {
        self.venues
            .venues
            .iter_mut()
            .map(|venue| &mut venue.adapter)
    }

    /// The markets the driver has a venue of, in market order.
    pub fn markets(&self) -> Vec<MarketId> {
        self.venues
            .venues
            .iter()
            .map(|venue| venue.adapter.market())
            .collect()
    }

    /// One step at `now`: tape, truth, drives, progress (module docs).
    ///
    /// # Errors
    ///
    /// [`DriverError::Host`] when execd failed durably (it is then fenced) or
    /// refused a read; [`DriverError::Feed`] when the tape could not be put
    /// together; [`DriverError::Venue`] when the venue refused a restore or a
    /// reconcile answer. A drive or a reconcile the host refuses by contract is
    /// recorded in the report instead.
    pub fn tick(&mut self, host: &mut HostService, now: Time) -> Result<DriverReport, DriverError> {
        let mut report = DriverReport::default();
        // The venues to seat this tick: not seated, and not waiting out a refused seating.
        let due: BTreeSet<usize> = self
            .venues
            .venues
            .iter()
            .enumerate()
            .filter(|(_, venue)| {
                !venue.seated
                    && venue
                        .seat_failure
                        .as_ref()
                        .is_none_or(|failure| now.monotonic_ns >= failure.retry_at_mono_ns)
            })
            .map(|(index, _)| index)
            .collect();
        let book = if self.restored && due.is_empty() {
            Vec::new()
        } else {
            host.execution_book()?
        };
        self.restored = true;
        // The after-market lane's instruments (정민님 결정 ⑦): what each
        // market's venues book — a Shadow or a paper account's orders and
        // positions — and what the runner holds (`OPEN_POSITION`, tier HELD).
        let mut held: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
        for venue in &self.venues.venues {
            held.entry(venue.adapter.market().code())
                .or_default()
                .extend(venue.adapter.booked_pairs().into_iter().map(|(_, i)| i));
        }
        for slot in &self.papers {
            held.entry(slot.venue.market().code())
                .or_default()
                .extend(slot.venue.booked_pairs().into_iter().map(|(_, i)| i));
        }
        for slot in &self.lives {
            held.entry(slot.venue.market().code())
                .or_default()
                .extend(slot.venue.booked_pairs().into_iter().map(|(_, i)| i));
        }
        for ((account, instrument), tier) in &self.demand_tiers {
            if *tier == ReconcileTier::Held
                && let Some(market) = self.market_of(account)
            {
                held.entry(market.code())
                    .or_default()
                    .insert(instrument.clone());
            }
        }
        for venue in &mut self.venues.venues {
            venue.adapter.note_instant(now.unix_ns);
            venue.feed.set_extended_instruments(
                held.remove(venue.adapter.market().code())
                    .unwrap_or_default(),
            );
            let advance = venue.feed.advance(&mut venue.adapter, now)?;
            report.feed.absorb(advance);
        }
        if !due.is_empty() {
            // After the tape: an order the old process lost track of is
            // re-derived on the tape up to `now` — into a venue not seated yet only (a market's
            // next session, module doc): a seated venue's book already holds its orders. A
            // refusal is that venue's alone (module doc, "A venue that cannot be seated").
            let mut refused: BTreeMap<usize, String> = BTreeMap::new();
            for order in &book {
                let index = match self.route(order.handoff.order.account_id()) {
                    Some(Route::Shadow(index)) => index,
                    // A paper or live order is its broker's; its venue seats
                    // it from execd's account book (`process_paper`,
                    // `process_live`).
                    Some(Route::Paper(_) | Route::Live(_)) => continue,
                    // A sealed order of an account no venue books has
                    // nothing left to route; a working one is never seated
                    // into a book that is not its account's — the account is
                    // isolated, the tick goes on (module doc).
                    None if order.record.state().is_terminal() => continue,
                    None => {
                        self.isolate(order.handoff.order.account_id(), ISOLATED_WORKING);
                        continue;
                    }
                };
                if !due.contains(&index) || refused.contains_key(&index) {
                    continue;
                }
                if let Err(error) = self.venues.venues[index]
                    .adapter
                    .restore_order(order, now.unix_ns)
                {
                    refused.insert(
                        index,
                        format!("{}: {error}", order.record.intent().intent_id()),
                    );
                    continue;
                }
                report.restored_orders += 1;
            }
            for index in due {
                let venue = &mut self.venues.venues[index];
                let Some(cause) = refused.remove(&index) else {
                    venue.seated = true;
                    venue.seat_failure = None;
                    continue;
                };
                let attempts = venue
                    .seat_failure
                    .as_ref()
                    .map_or(0, |failure| failure.attempts)
                    .saturating_add(1);
                let wait_ns = seat_retry_ns(attempts);
                if venue
                    .seat_failure
                    .as_ref()
                    .is_none_or(|failure| failure.cause != cause)
                {
                    report.faults.push(format!(
                        "{VENUE_SEAT_REFUSED}: the {} venue: {cause} - its intents and truth wait, \
                         every other venue goes on; tried again in {} s",
                        venue.adapter.market().code(),
                        wait_ns / 1_000_000_000
                    ));
                }
                venue.seat_failure = Some(SeatFailure {
                    cause,
                    attempts,
                    retry_at_mono_ns: now.monotonic_ns.saturating_add(wait_ns),
                });
            }
        }
        // The brokers' news before anything is driven: fills move truth and
        // capital, and an ambiguous send may be named.
        self.process_paper(host, now, &mut report)?;
        self.process_live(host, now, &mut report)?;

        let queue = host.drive_queue(now)?;
        report.queued = queue.len();
        let (known, new): (Vec<String>, Vec<String>) = queue
            .into_iter()
            .partition(|intent_id| self.orders.contains_key(intent_id));
        // The pairs of the new intents this tick can drive whose truth at
        // execd is not fresh: each is answered before the drives, so the
        // intent's preflight judges truth made on its request.
        let mut requested = BTreeSet::new();
        for intent_id in new
            .iter()
            .take(MAX_DRIVES_PER_TICK.saturating_sub(known.len()))
        {
            let Some((account_id, instrument)) = host.execution_pair(intent_id)? else {
                continue;
            };
            if self.route(&account_id).is_none()
                || host.execution_truth_fresh(&account_id, instrument.as_str(), now)?
            {
                continue;
            }
            let key = (account_id.clone(), instrument.as_str().to_string());
            self.register(&account_id, instrument);
            requested.insert(key);
        }
        // Only an order the venue holds can have moved at execd without the
        // venue: an intent refused before it reached the venue is still `INTENT`,
        // which every answer rightly omits.
        let held: BTreeSet<(String, String)> = known
            .iter()
            .filter_map(|intent_id| {
                let key = self.orders.get(intent_id)?;
                let venue = self.venues.of_account(&key.0)?;
                self.venues.venues[venue]
                    .adapter
                    .submitted_at_ns(intent_id)
                    .map(|_| key.clone())
            })
            .collect();
        self.reconcile_due(host, now, &held, &requested, &mut report)?;

        // A paper drive that may send blocks the loop up to the venue's
        // submit wait, so a tick makes at most `MAX_PAPER_SENDS_PER_TICK` of
        // them — protective exits and cancels before new risk — and the rest
        // wait for the next tick: the Shadow loop is held up by one send at
        // most.
        let mut ranked = Vec::with_capacity(known.len() + new.len());
        for intent_id in known.iter().chain(new.iter()) {
            let paper = self.paper_drive(host, intent_id)?;
            ranked.push((paper, intent_id.clone()));
        }
        ranked.sort_by_key(|(paper, _)| paper.is_some_and(|drive| drive.new_risk));
        // O-30: an intent no longer queued is no longer waiting for its market, nor held.
        self.unobserved
            .retain(|intent_id, _| ranked.iter().any(|(_, queued)| queued == intent_id));
        self.held
            .retain(|intent_id, _| ranked.iter().any(|(_, queued)| queued == intent_id));
        let mut halted = false;
        let mut paper_sends = 0_usize;
        for (paper, intent_id) in &ranked {
            // O-30: a broker order that adds no risk and may send is watched until it goes.
            let exit = paper.is_some_and(|drive| drive.may_send && !drive.new_risk);
            if halted
                || report.drives >= MAX_DRIVES_PER_TICK
                || host.snapshot().unacked_frames > OUTBOX_BUDGET
            {
                report.deferred += 1;
                if exit {
                    self.hold(host, intent_id, EXIT_DEFERRED, now)?;
                }
                continue;
            }
            if paper.is_some_and(|drive| drive.may_send) {
                if paper_sends >= MAX_PAPER_SENDS_PER_TICK {
                    report.deferred += 1;
                    if exit {
                        self.hold(host, intent_id, EXIT_DEFERRED, now)?;
                    }
                    continue;
                }
                // O-30: the tick's one send is the one that asked a broker. A drive refused
                // before it — no tape point, a preflight or venue deny — waited on nothing and
                // leaves the send to the next order: on 11-03 LXP's exit, refused at preflight
                // first in rank every tick, deferred GCT's and OMCL's stops and SHOP's exit
                // from 04:57 until the 06:00 close.
                let asked = host.broker_calls();
                let refusals = report.refused.len();
                halted = !self.drive(host, now, intent_id, &mut report)?;
                if host.broker_calls() != asked {
                    paper_sends += 1;
                }
                if exit {
                    match report
                        .refused
                        .get(refusals..)
                        .and_then(|new| new.iter().find(|refusal| refusal.intent_id == *intent_id))
                    {
                        Some(refusal) => {
                            let reason = refusal.reason.clone();
                            self.hold(host, intent_id, &reason, now)?;
                        }
                        None => {
                            self.held.remove(intent_id);
                        }
                    }
                }
                continue;
            }
            halted = !self.drive(host, now, intent_id, &mut report)?;
        }
        report.exits_held = self.exits_held(now);
        report.isolated = self
            .isolated
            .iter()
            .map(|(account, reason)| format!("{account}: {reason}"))
            .collect();
        // Working orders last: a poll's news can wait a tick, a new exit cannot. They have their
        // own [`MAX_DRIVES_PER_TICK`] (O-30 safety audit 4): sixteen drives refused before any
        // broker — entries waiting for their market — held every working order's poll a tick.
        if !halted {
            let polls_from = report.drives;
            for intent_id in host.progress_queue(now)? {
                if report.drives.saturating_sub(polls_from) >= MAX_DRIVES_PER_TICK
                    || host.snapshot().unacked_frames > OUTBOX_BUDGET
                    || !self.drive(host, now, &intent_id, &mut report)?
                {
                    break;
                }
            }
        }
        // A kill switch that does not read held this tick's new risk: said
        // apart from a kill (`kill_source.rs`).
        if let Some(why) = self.kills.unreadable() {
            report
                .faults
                .push(format!("{}: {why}", super::KILL_SOURCE_UNREADABLE));
        }
        Ok(report)
    }

    /// Execd's whole book (`HostService::execution_book`) against every
    /// venue's ([`ShadowExecutionAdapter::reconcile_book`], module doc "The
    /// venue's account book"): each venue judges the accounts it books, and an
    /// order that reached the broker on an account no venue books is a
    /// divergence of its own — nobody could have answered for it.
    ///
    /// # Errors
    ///
    /// [`DriverError::Venue`] when a venue could not state its book.
    pub fn reconcile_book(&self, book: &[BookedOrder]) -> Result<BookReconcile, DriverError> {
        let mut report = BookReconcile::default();
        for venue in &self.venues.venues {
            report.absorb(venue.adapter.reconcile_book(book)?);
        }
        // A paper account's orders are its broker's, judged by the paper
        // venue's own reconcile (`KisPaperVenue::observe`), never here: a
        // paper fault must not hold the Shadow venues' readiness — nor does a
        // `PAPER` order of an account whose paper venue left the deployment
        // (it is isolated, `ExecdDriver::isolated`).
        for order in book {
            let intent = order.record.intent();
            // A paper or live order is its broker's (the venue's own reconcile).
            if order.handoff.mode.submits_to_broker() {
                continue;
            }
            if order.record.order_id().is_some() && self.route(intent.account_id()).is_none() {
                report.orders += 1;
                report.divergences.push(format!(
                    "order {}: account {} is booked by no shadow venue",
                    intent.intent_id(),
                    intent.account_id()
                ));
            }
        }
        Ok(report)
    }

    /// Drives one intent and restates its pair when the venue answered.
    /// `Ok(false)` when that restatement could not be made: a later intent on
    /// the pair would be judged on `RECOVERING` truth and refused for good, so
    /// the tick drives nothing more.
    fn drive(
        &mut self,
        host: &mut HostService,
        now: Time,
        intent_id: &str,
        report: &mut DriverReport,
    ) -> Result<bool, DriverError> {
        // By the order's account: a paper order goes to its broker.
        let account = match self.orders.get(intent_id) {
            Some((account, _)) => Some(account.clone()),
            None => host.execution_pair(intent_id)?.map(|(account, _)| account),
        };
        match account.as_deref().map(|a| (a, self.route(a))) {
            Some((_, Some(Route::Paper(paper)))) => {
                return self.drive_paper(host, now, intent_id, paper, report);
            }
            Some((_, Some(Route::Live(live)))) => {
                return self.drive_live_venue(host, now, intent_id, live, report);
            }
            // T2.3: a declared paper account whose venue is not opened — its
            // new order refused by the disabled code, by name.
            Some((account, None)) if self.disabled_papers.contains_key(account) => {
                let account = account.to_string();
                return self.drive_disabled_paper(host, now, intent_id, &account, report);
            }
            // No venue books it: the chain refuses it below (no venue answers
            // it), and the account is isolated for the report.
            Some((account, None)) => self.isolate(account, ISOLATED_NO_VENUE),
            // A Shadow venue not seated (its seating refused, module doc "A venue that cannot
            // be seated"): its book would answer short of execd's orders, so the intent waits
            // queued — never refused on a book that is not whole.
            Some((_, Some(Route::Shadow(index)))) if !self.venues.venues[index].seated => {
                report.deferred += 1;
                return Ok(true);
            }
            _ => {}
        }
        let mut probe = Probe {
            venues: &mut self.venues,
            seen: Seen::default(),
        };
        let result = host.drive_execution(intent_id, &mut probe, now, CrashPoint::None);
        let seen = probe.seen;
        report.drives += 1;
        let pair = self.learn(intent_id, &seen, report);
        match result {
            Ok(()) => {}
            Err(HostError::Contract(reason)) => {
                report.refused.push(refused_drive(host, intent_id, reason));
            }
            Err(error) => return Err(error.into()),
        }
        if (seen.submitted || seen.cancelled || seen.news)
            && let Some(key) = pair
        {
            return self.reconcile_pair(host, now, &key, report);
        }
        Ok(true)
    }

    /// Records what one drive showed and returns the order's pair: the pair is
    /// watched and its instrument fed from now on, and a pair the venue
    /// answered for is marked for restatement.
    fn learn(
        &mut self,
        intent_id: &str,
        seen: &Seen,
        report: &mut DriverReport,
    ) -> Option<(String, String)> {
        if seen.preflight {
            report.intents_driven += 1;
        }
        if seen.submitted {
            report.submissions += 1;
        }
        if seen.cancelled {
            report.cancels_driven += 1;
        }
        if seen.polled {
            report.polls += 1;
            report.polls_answered += usize::from(seen.news);
        }
        if !seen.preflight && !seen.cancelled && !seen.polled {
            report.settled += 1;
        }
        report.fills += seen.fills;
        report.filled_qty = report.filled_qty.saturating_add(seen.filled_qty);
        let (account, instrument) = seen.order.as_ref()?;
        if let Ok(venue) = self.venues.account_venue(account) {
            venue.feed.register(instrument.clone());
        }
        let key = (account.clone(), instrument.as_str().to_string());
        self.orders.insert(intent_id.to_string(), key.clone());
        let pair = self
            .pairs
            .entry(key.clone())
            .or_insert_with(|| Pair::new(instrument.clone()));
        if seen.submitted || seen.cancelled || seen.news {
            pair.dirty = true;
        }
        Some(key)
    }

    /// Reconciles the pairs `requested` for new intents, then every due pair
    /// of the reconcile scope, round-robin from the pair after the last one
    /// this pass reconciled, at most [`MAX_RECONCILES_PER_TICK`] of those.
    ///
    /// A pair with an intent of this driver still queued is left for that
    /// intent's drive: execd may already have moved the order (a runtime cancel
    /// is applied the moment its frame arrives) while the venue has not been
    /// asked yet, and the two books would disagree for no reason but timing.
    /// The drive restates the pair as soon as the venue has answered.
    fn reconcile_due(
        &mut self,
        host: &mut HostService,
        now: Time,
        held: &BTreeSet<(String, String)>,
        requested: &BTreeSet<(String, String)>,
        report: &mut DriverReport,
    ) -> Result<(), DriverError> {
        // One per new intent this tick can drive: the requests are bounded by
        // the drives, not by the routine budget below.
        for key in requested {
            if held.contains(key) {
                continue;
            }
            if self.reconcile_pair(host, now, key, report)? {
                report.reconcile_requested += 1;
            }
        }
        let (scope, out_of_session) = self.tiered_scope(Some(now.unix_ns));
        report.reconcile_scope = scope.len();
        report.reconcile_out_of_session = out_of_session;
        // Each market its own budget and cursor (lead 46 2026-10-13 B (2)): a
        // board of one market never starves another's pairs.
        let mut markets: BTreeMap<&'static str, MarketReconcileQueue> = BTreeMap::new();
        for (key, tier) in scope {
            let code = self.market_of(&key.0).map_or("", MarketId::code);
            markets.entry(code).or_default().push((tier, key));
        }
        // Draining: no new risk is admitted any more and the runtime is on its
        // way out, so a routine restatement would only leave a frame nobody
        // acknowledges. A pair the venue answered for is still restated.
        let draining =
            host.snapshot().lifecycle_state == stock_runtime::lifecycle::ServiceState::Draining;
        for (code, mut keys) in markets {
            // Tier first, then pair order; the last tier from the cursor on.
            keys.sort();
            let split = keys.partition_point(|(tier, _)| *tier < ReconcileTier::Rest);
            let rest = &keys[split..];
            let start = self
                .cursors
                .get(code)
                .map_or(0, |cursor| rest.partition_point(|(_, key)| key <= cursor));
            let order = keys[..split]
                .iter()
                .chain(rest[start..].iter())
                .chain(rest[..start].iter());
            let mut done = 0;
            for (tier, key) in order {
                if !self
                    .pairs
                    .get(key)
                    .is_some_and(|pair| pair.due(now) && (pair.dirty || !draining))
                {
                    continue;
                }
                if done >= MAX_RECONCILES_PER_TICK || held.contains(key) {
                    report.reconcile_deferred += 1;
                    continue;
                }
                if self.reconcile_pair(host, now, key, report)? {
                    done += 1;
                    if *tier == ReconcileTier::Rest {
                        self.cursors.insert(code, key.clone());
                    }
                }
            }
        }
        Ok(())
    }

    /// Hands the venue's answer for one pair at `now` to execd. `Ok(false)`
    /// when it could not be handed over this tick (outbox budget, a wall clock
    /// behind the pair's last answer, a contract refusal); the pair then stays
    /// due.
    fn reconcile_pair(
        &mut self,
        host: &mut HostService,
        now: Time,
        key: &(String, String),
        report: &mut DriverReport,
    ) -> Result<bool, DriverError> {
        match self.route(&key.0) {
            Some(Route::Paper(paper)) => {
                return self.reconcile_paper(host, now, key, paper, report);
            }
            Some(Route::Live(live)) => return self.reconcile_live(host, now, key, live, report),
            _ => {}
        }
        let Some(pair) = self.pairs.get_mut(key) else {
            return Ok(false);
        };
        let index = match pair.observed {
            Some((at, _)) if now.unix_ns < at => {
                pair.dirty = true;
                report.reconcile_clock_skipped += 1;
                return Ok(false);
            }
            Some((at, index)) if now.unix_ns == at => {
                index
                    .checked_add(1)
                    .ok_or_else(|| DomainError::InvalidField {
                        field: "observation_id".to_string(),
                        reason: "answers at one instant exceed u32".to_string(),
                    })?
            }
            _ => 0,
        };
        let (account_id, _) = key;
        let instrument = pair.instrument.clone();
        let Some(venue) = self.venues.of_account(account_id) else {
            report.reconcile_refused.push(ReconcileRefusal {
                account_id: account_id.clone(),
                instrument_id: instrument.as_str().to_string(),
                reason: "no shadow venue books the account".to_string(),
            });
            return Ok(false);
        };
        // A venue not seated would state truth short of execd's orders: none is stated until it
        // is (module doc, "A venue that cannot be seated").
        if !self.venues.venues[venue].seated {
            if let Some(pair) = self.pairs.get_mut(key) {
                pair.dirty = true;
            }
            report.reconcile_deferred += 1;
            return Ok(false);
        }
        let mut observation = self.venues.venues[venue].adapter.observe(
            account_id,
            &instrument,
            now.unix_ns,
            RECONCILE_VALIDITY_NS,
        )?;
        if host
            .snapshot()
            .unacked_frames
            .saturating_add(reconcile_frames(&observation))
            > EXECD_OUTSTANDING_FRAMES
        {
            // Half a restatement would leave working orders in
            // `UNKNOWN_RECOVERY` until the next one: none is made instead.
            if let Some(pair) = self.pairs.get_mut(key) {
                pair.dirty = true;
            }
            report.reconcile_deferred += 1;
            report.reconcile_deferred_outbox += 1;
            return Ok(false);
        }
        observation.observation_id = observation_id(account_id, &instrument, now.unix_ns, index);
        let observation_id = observation.observation_id.clone();
        let market = self.market_of(account_id);
        match host.reconcile_execution(observation, now) {
            Ok(()) => {
                if let Some(pair) = self.pairs.get_mut(key) {
                    if let (Some(market), Some(previous)) = (market, pair.reconciled_mono_ns) {
                        report
                            .revisits
                            .push((market, now.monotonic_ns.saturating_sub(previous)));
                    }
                    pair.reconciled_mono_ns = Some(now.monotonic_ns);
                    pair.observed = Some((now.unix_ns, index));
                    pair.dirty = false;
                }
                report.reconciled.push(Reconciled {
                    account_id: account_id.clone(),
                    instrument_id: instrument.as_str().to_string(),
                    observation_id,
                });
                Ok(true)
            }
            // The transport's refusal of this answer's frame is this pair's
            // trouble, not the tick's: the drives still go (2026-10-13).
            Err(error @ (HostError::Contract(_) | HostError::Ipc(_))) => {
                if let Some(pair) = self.pairs.get_mut(key) {
                    pair.dirty = true;
                }
                report.reconcile_refused.push(ReconcileRefusal {
                    account_id: account_id.clone(),
                    instrument_id: instrument.as_str().to_string(),
                    reason: match error {
                        HostError::Contract(reason) => reason.to_string(),
                        other => other.to_string(),
                    },
                });
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    // ─────────────────────────────────────────────── the paper venues

    /// Each paper venue's news (module doc): seats execd's orders at the
    /// first tick (with the branch each accepted answer stated), takes the
    /// fills and refusals the notices brought, follows the notice channel's
    /// continuity, matches every order in `UNKNOWN_RECOVERY` to the broker's
    /// evidence and resolves it only on a unique match, restates a working
    /// order from its broker row when the notices cannot say (a gap, held
    /// fills, a `DAY` order past its date — `KisPaperVenue::check_working`),
    /// and sends the account's cash to the runtime when the broker said
    /// something new.
    ///
    /// A paper venue's own trouble never fails the tick: an answer it cannot
    /// state or execd refuses degrades the venue (`PaperTickReport::faults`)
    /// and the Shadow venues go on. Only a durable failure — execd fenced —
    /// ends the tick.
    fn process_paper(
        &mut self,
        host: &mut HostService,
        now: Time,
        report: &mut DriverReport,
    ) -> Result<(), DriverError> {
        for paper in 0..self.papers.len() {
            let account = self.papers[paper].venue.account_id().to_string();
            let mut tick = PaperTickReport {
                account_id: account.clone(),
                ..PaperTickReport::default()
            };
            let book =
                host.account_book(&account, now.unix_ns.saturating_sub(PAPER_SEAT_WINDOW_NS))?;
            if !self.papers[paper].seated {
                self.papers[paper].venue.seat(&book);
                // The branch each accepted answer stated, on file: a cancel
                // after a restart names it.
                for booked in &book {
                    let intent = booked.handoff.order.intent_id();
                    if let Some(org_no) = host
                        .broker_attempt(intent)?
                        .and_then(|attempt| attempt.broker_org_no)
                    {
                        self.papers[paper].venue.note_branch(intent, &org_no);
                    }
                }
                self.papers[paper].seated = true;
            }
            for booked in &book {
                self.register(&account, booked.handoff.order.instrument_id().clone());
            }
            let poll = self.papers[paper].venue.poll(now.unix_ns);
            tick.orphans += poll.orphans;
            tick.duplicates += poll.duplicates;
            tick.anomalies.extend(poll.anomalies);
            for fill in poll.fills {
                self.apply_paper(
                    host,
                    now,
                    paper,
                    &fill.intent_id,
                    &fill.event_id,
                    fill.event,
                    fill.received_at_ns,
                    &mut tick,
                )?;
            }
            for (intent, event) in poll.refusals {
                let id = format!("paper-refused:{intent}");
                self.apply_paper(
                    host,
                    now,
                    paper,
                    &intent,
                    &id,
                    event,
                    now.unix_ns,
                    &mut tick,
                )?;
            }
            self.papers[paper]
                .venue
                .track_continuity(&book, now.unix_ns);
            for booked in &book {
                // Sealed before this tick: nothing to establish (a fill or a
                // refusal this tick applied seals, never unseals).
                if booked.record.state().is_terminal() {
                    continue;
                }
                let intent = booked.handoff.order.intent_id();
                let Some(current) = host.execution_order(intent)? else {
                    continue;
                };
                match current.record.state() {
                    OrderState::UnknownRecovery => {
                        self.paper_unknown(host, now, paper, &current, &mut tick)?;
                    }
                    state
                        if !state.is_terminal()
                            && !matches!(state, OrderState::Intent | OrderState::Preflight) =>
                    {
                        self.paper_working(host, now, paper, &current, &mut tick)?;
                    }
                    _ => {}
                }
            }
            self.paper_sealed(host, now, paper, &account, &mut tick)?;
            // The orders execd's book has sealed hold no cash in the broker's rows (US 미체결
            // 매수 금액): as the tick's book read them — one sealed this tick counts from the
            // next.
            self.papers[paper]
                .venue
                .note_execd_states(book.iter().filter_map(|booked| {
                    booked
                        .record
                        .order_id()
                        .map(|id| (id.as_str(), booked.record.state()))
                }));
            // US: the trade date's opening cash, what the working buys' hold is counted from.
            self.papers[paper].venue.note_day_open_cash(now.unix_ns);
            let cash = self.papers[paper].venue.cash_observation(now.unix_ns);
            if self.papers[paper].venue.cash_due(&cash) {
                match host.publish_broker_cash(cash.clone(), now) {
                    Ok(true) => {
                        self.papers[paper].venue.note_published(&cash);
                        self.papers[paper].venue.clear_fault(FAULT_CASH);
                        tick.cash_published = true;
                    }
                    Ok(false) => {}
                    Err(HostError::Contract(reason)) => {
                        self.papers[paper].venue.note_fault(
                            FAULT_CASH,
                            "execd refused the broker cash observation: the runner's copy ages",
                        );
                        tick.faults.push(format!("cash: {reason}"));
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            report.paper.push(tick);
        }
        Ok(())
    }

    /// One paper order in `UNKNOWN_RECOVERY`: matched to the broker's
    /// evidence and resolved only on a unique match
    /// (`KisPaperVenue::match_unknown`); the fills kept while it was unknown
    /// follow its naming.
    fn paper_unknown(
        &mut self,
        host: &mut HostService,
        now: Time,
        paper: usize,
        current: &BookedOrder,
        tick: &mut PaperTickReport,
    ) -> Result<(), DriverError> {
        let intent = current.handoff.order.intent_id();
        let Some(attempt) = host.broker_attempt(intent)? else {
            return Ok(());
        };
        // SB-48 3(b): execd's book of the pair, the ground the broker's
        // balance is read against when no daily-order row comes.
        let order = &current.handoff.order;
        let holding = host.book_holding(
            order.account_id(),
            order.instrument_id().as_str(),
            intent,
            now,
        )?;
        let verdict =
            self.papers[paper]
                .venue
                .match_unknown(&attempt, current, Some(&holding), now.unix_ns);
        match verdict {
            UnknownVerdict::Resolved(resolution) => {
                match host.resolve_broker_unknown(intent, &resolution, now) {
                    Ok(()) => {
                        tick.unknown_resolved += 1;
                        let fills = match &resolution.broker_order_id {
                            Some(id) => self.papers[paper].venue.bind(
                                intent,
                                id.as_str(),
                                &current.handoff.order,
                            ),
                            None => Ok(Vec::new()),
                        };
                        let mut fills = match fills {
                            Ok(fills) => fills,
                            Err(reason) => {
                                tick.anomalies.push(format!("{intent}: {reason}"));
                                Vec::new()
                            }
                        };
                        if let Some(org_no) = &resolution.broker_org_no {
                            self.papers[paper].venue.note_branch(intent, org_no);
                        }
                        fills.extend(self.papers[paper].venue.take_deferred(intent));
                        for fill in fills {
                            self.apply_paper(
                                host,
                                now,
                                paper,
                                &fill.intent_id,
                                &fill.event_id,
                                fill.event,
                                fill.received_at_ns,
                                tick,
                            )?;
                        }
                    }
                    Err(HostError::Contract(reason)) => {
                        tick.events_refused.push(format!("{intent}: {reason}"));
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            UnknownVerdict::Pending(_) => tick.unknown_pending += 1,
            UnknownVerdict::ManualIntervention(reason) => {
                tick.unknown_manual.push(format!("{intent}: {reason}"));
            }
        }
        Ok(())
    }

    /// One working paper order: restated from its broker row when the
    /// notices cannot say what became of it (`KisPaperVenue::check_working`),
    /// or held in `UNKNOWN_RECOVERY` when that row never comes for an order
    /// past its session.
    fn paper_working(
        &mut self,
        host: &mut HostService,
        now: Time,
        paper: usize,
        current: &BookedOrder,
        tick: &mut PaperTickReport,
    ) -> Result<(), DriverError> {
        let intent = current.handoff.order.intent_id();
        match self.papers[paper].venue.check_working(current, now.unix_ns) {
            WorkingVerdict::Fine => {}
            WorkingVerdict::Waiting(_) => tick.rows_waiting += 1,
            WorkingVerdict::Resolve(resolution) => {
                match host.resolve_broker_row(intent, &resolution, now) {
                    Ok(()) => {
                        tick.rows_resolved += 1;
                        self.touch(&current.handoff.order);
                    }
                    Err(HostError::Contract(reason)) => {
                        self.papers[paper].venue.require_row(intent);
                        tick.events_refused.push(format!("{intent}: {reason}"));
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            WorkingVerdict::Hold(reason) => match host.hold_broker_unknown(intent, &reason, now) {
                Ok(()) => {
                    tick.held_unknown.push(format!("{intent}: {reason}"));
                    self.touch(&current.handoff.order);
                }
                Err(HostError::Contract(refusal)) => {
                    tick.events_refused.push(format!("{intent}: {refusal}"));
                }
                Err(error) => return Err(error.into()),
            },
        }
        Ok(())
    }

    /// The account's sealed BUYs whose lots wait for the broker's average
    /// (`HostService::sealed_without_average`), asked on every pass — at boot
    /// and after — until answered: each is restated with the average the
    /// venue finds (`KisPaperVenue::sealed_average`), which the runner's lot
    /// takes as the answer it could not price (its shares, cost and candidate
    /// move as on a fill). The question is execd's durable record, so a
    /// restart asks it again; once answered it is not listed.
    fn paper_sealed(
        &mut self,
        host: &mut HostService,
        now: Time,
        paper: usize,
        account: &str,
        tick: &mut PaperTickReport,
    ) -> Result<(), DriverError> {
        if !self.papers[paper].venue.sealed_due(now.unix_ns) {
            return Ok(());
        }
        for order in host.sealed_without_average(account)? {
            let intent = order.handoff.order.intent_id();
            let holding = host.book_holding(
                account,
                order.handoff.order.instrument_id().as_str(),
                intent,
                now,
            )?;
            let venue = &mut self.papers[paper].venue;
            match venue.sealed_average(
                &order.handoff.order,
                &order.record,
                Some(&holding),
                now.unix_ns,
            ) {
                SealedAverage::Restate(resolution) => {
                    match host.restate_sealed_average(intent, &resolution, now) {
                        Ok(()) => {
                            tick.sealed_priced += 1;
                            self.touch(&order.handoff.order);
                        }
                        Err(HostError::Contract(reason)) => {
                            tick.events_refused.push(format!("{intent}: {reason}"));
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
                SealedAverage::Waiting(_) => tick.rows_waiting += 1,
                SealedAverage::Unpriced(reason) => {
                    if venue.note_sealed_unpriced(intent, &reason) {
                        tick.sealed_unpriced.push(format!("{intent}: {reason}"));
                    }
                }
            }
        }
        Ok(())
    }

    /// Notes that something moved `order`'s pair at execd: it is registered
    /// and restated at the next chance.
    fn touch(&mut self, order: &OrderIntent) {
        let account = order.account_id().to_string();
        let instrument = order.instrument_id().clone();
        let key = (account.clone(), instrument.as_str().to_string());
        self.register(&account, instrument);
        self.orders
            .insert(order.intent_id().to_string(), key.clone());
        if let Some(pair) = self.pairs.get_mut(&key) {
            pair.dirty = true;
        }
    }

    /// Takes one broker event of a paper order: judged against execd's
    /// record first, so a notice the order cannot take is reported and left —
    /// never a durable failure that would fence execd (and its Shadow venues)
    /// for a paper notice. A fill of an order in `UNKNOWN_RECOVERY` waits in
    /// the venue until reconciliation names the order; a refusal of one is
    /// that naming (the broker refused the order it accepted). A refusal the
    /// order cannot take as it stands (it filled in part) is left to the
    /// order's broker row (`KisPaperVenue::require_row`).
    #[allow(clippy::too_many_arguments)]
    fn apply_paper(
        &mut self,
        host: &mut HostService,
        now: Time,
        paper: usize,
        intent_id: &str,
        event_id: &str,
        event: OrderEvent,
        received_at_ns: i64,
        tick: &mut PaperTickReport,
    ) -> Result<(), DriverError> {
        let Some(order) = host.execution_order(intent_id)? else {
            tick.events_refused
                .push(format!("{intent_id}: execd holds no such order"));
            return Ok(());
        };
        if order.record.state() == OrderState::UnknownRecovery {
            match event {
                OrderEvent::Fill { .. } => {
                    self.papers[paper].venue.defer(super::kis_venue::PaperFill {
                        intent_id: intent_id.to_string(),
                        event_id: event_id.to_string(),
                        event,
                        received_at_ns,
                    });
                }
                OrderEvent::Rejected { reason } => {
                    self.refused_unknown(host, now, &order, &reason, tick)?;
                }
                other => tick.events_refused.push(format!(
                    "{intent_id}: {other:?} of an order awaiting reconciliation"
                )),
            }
            return Ok(());
        }
        if let Err(error) = stock_execution::reduce_order(&order.record, &event) {
            if matches!(event, OrderEvent::Rejected { .. }) && working_order(order.record.state()) {
                self.papers[paper].venue.require_row(intent_id);
            }
            tick.events_refused.push(format!("{intent_id}: {error}"));
            return Ok(());
        }
        match host.intake_execution(event_id, intent_id, event, now, CrashPoint::None) {
            Ok(()) => tick.events_applied += 1,
            Err(HostError::Contract(reason)) => {
                tick.events_refused.push(format!("{intent_id}: {reason}"));
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
        self.touch(&order.handoff.order);
        Ok(())
    }

    /// The broker refused an order execd holds in `UNKNOWN_RECOVERY` (its
    /// refusal notice): the order is named `REJECTED` through
    /// reconciliation — the one way out of `UNKNOWN_RECOVERY` — when nothing
    /// of it filled. One that filled in part cannot be a refusal of the
    /// whole; it waits for its broker row.
    fn refused_unknown(
        &mut self,
        host: &mut HostService,
        now: Time,
        order: &BookedOrder,
        reason: &str,
        tick: &mut PaperTickReport,
    ) -> Result<(), DriverError> {
        let intent_id = order.handoff.order.intent_id();
        if order.record.cumulative_filled().raw() != 0 {
            tick.events_refused.push(format!(
                "{intent_id}: a refusal of an order that filled in part: its broker row decides"
            ));
            return Ok(());
        }
        let zero = stock_domain::numeric::Qty::new(0, 0)?;
        let resolution = super::BrokerResolution {
            broker_order_id: order.record.order_id().cloned(),
            observed: OrderState::Rejected,
            cumulative_filled: zero,
            avg_fill_price: None,
            cancelled: None,
            broker_org_no: None,
            evidence: format!("the broker's refusal notice: {reason}"),
        };
        match host.resolve_broker_unknown(intent_id, &resolution, now) {
            Ok(()) => {
                tick.events_applied += 1;
                self.touch(&order.handoff.order);
            }
            Err(HostError::Contract(refusal)) => {
                tick.events_refused.push(format!("{intent_id}: {refusal}"));
            }
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// T2.3: one order of a declared paper account whose venue execd did not
    /// open ([`ExecdDriver::note_paper_disabled`]). One not yet sent is
    /// refused by the venue's disabled code through the chain's own broker
    /// path ([`RefusingBroker`]: its `PreflightDenied`, the code and reason as
    /// its JSON, before anything could leave) — the runtime's re-issue backoff
    /// then holds the next protective sell of the lot, and the venue's status
    /// states the lot unprotected (`PAPER_HOLDINGS_UNPROTECTED`). One already
    /// at the broker has no venue here to follow it: the account is isolated,
    /// as an account no venue books.
    fn drive_disabled_paper(
        &mut self,
        host: &mut HostService,
        now: Time,
        intent_id: &str,
        account: &str,
        report: &mut DriverReport,
    ) -> Result<bool, DriverError> {
        let Some((code, detail)) = self.disabled_papers.get(account).cloned() else {
            return Ok(true);
        };
        let Some(order) = host.execution_order(intent_id)? else {
            return Ok(true);
        };
        report.drives += 1;
        if !matches!(
            order.record.state(),
            OrderState::Intent | OrderState::Preflight
        ) {
            self.isolate(account, ISOLATED_NO_VENUE);
            report.refused.push(DriveRefusal {
                intent_id: intent_id.to_string(),
                reason: format!(
                    "{code}: the paper venue of {account} is not opened - its working order \
                     has no venue to follow it ({detail})"
                ),
            });
            return Ok(true);
        }
        report.intents_driven += 1;
        let mut refusing = RefusingBroker {
            venue: stock_execution::BrokerVenue::KisPaper,
            deny: super::VenueDeny::new(
                code,
                format!(
                    "the paper venue of {account} is DISABLED ({code}: {detail}) - nothing is \
                     sent; what the account holds is unprotected here until the venue opens"
                ),
                !order.handoff.plan.purpose.is_new_risk(),
            ),
        };
        let mut probe = Probe {
            venues: &mut self.venues,
            seen: Seen::default(),
        };
        let result = host.drive_broker_execution(
            intent_id,
            &mut probe,
            &mut refusing,
            None,
            now,
            CrashPoint::None,
        );
        match result {
            Ok(()) => {}
            Err(HostError::Contract(reason)) => report.refused.push(DriveRefusal {
                intent_id: intent_id.to_string(),
                reason: format!("{code}: {reason}"),
            }),
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }

    /// Drives one paper intent through `HostService::drive_broker_execution`:
    /// preflight on the market's Shadow tape and the venue's account answer,
    /// the venue's own authority, one send. The pair is restated once the
    /// broker's balance has caught up with it. A protective exit on an
    /// instrument with no KRX code declared is refused by the venue and
    /// handed to an operator. An account answer the venue cannot state
    /// degrades the venue and drives nothing — the tick goes on.
    fn drive_paper(
        &mut self,
        host: &mut HostService,
        now: Time,
        intent_id: &str,
        paper: usize,
        report: &mut DriverReport,
    ) -> Result<bool, DriverError> {
        report.drives += 1;
        let Some(tape) = self.tape_of(paper) else {
            report.refused.push(DriveRefusal {
                intent_id: intent_id.to_string(),
                reason: "the paper venue has no Shadow tape".to_string(),
            });
            return Ok(true);
        };
        let Some(order) = host.execution_order(intent_id)? else {
            return Ok(true);
        };
        let account = order.handoff.order.account_id().to_string();
        let instrument = order.handoff.order.instrument_id().clone();
        let book = host.account_book(&account, now.unix_ns.saturating_sub(PAPER_SEAT_WINDOW_NS))?;
        // The account's lot revisions read every record of its history: kept
        // until the next execution event (`execution_event_seq`).
        let seq = host.execution_event_seq()?;
        let lots = match self.lot_cache.get(&account) {
            Some((at, lots)) if *at == seq => lots.clone(),
            _ => {
                let lots = host.lot_revisions(&account)?;
                self.lot_cache.insert(account.clone(), (seq, lots.clone()));
                lots
            }
        };
        let observed = match self.papers[paper]
            .venue
            .account_snapshot(&book, lots, now.unix_ns)
        {
            Ok(observed) => {
                self.papers[paper].venue.clear_fault(FAULT_ACCOUNT);
                observed
            }
            Err(error) => {
                self.papers[paper].venue.note_fault(
                    FAULT_ACCOUNT,
                    "the paper account answer cannot be stated: nothing is driven",
                );
                report.refused.push(DriveRefusal {
                    intent_id: intent_id.to_string(),
                    reason: format!("the paper account answer cannot be stated: {error}"),
                });
                return Ok(true);
            }
        };
        let capability = self.papers[paper].venue.order_capability().is_ok();
        let authority = self.papers[paper].venue.authority().clone();
        let lot_size = self.papers[paper].venue.lot_size();
        if matches!(
            order.record.state(),
            OrderState::Intent | OrderState::Preflight
        ) {
            report.intents_driven += 1;
            if !order.handoff.plan.purpose.is_new_risk()
                && !self.papers[paper].venue.symbol_declared(&instrument)
            {
                self.papers[paper].venue.escalate(
                    intent_id,
                    "a protective exit on an instrument with no KRX code declared: refused, \
                     an operator decides",
                );
            }
        }
        let mut view = PaperPreflight::new(
            &self.venues.venues[tape].adapter,
            observed,
            capability,
            lot_size,
        );
        let result = host.drive_broker_execution(
            intent_id,
            &mut view,
            &mut self.papers[paper].venue,
            Some(&authority),
            now,
            CrashPoint::None,
        );
        self.touch(&order.handoff.order);
        let slot = self
            .papers
            .get(paper)
            .map(|slot| slot.venue.account_id().to_string())
            .unwrap_or_default();
        match report.paper.iter_mut().find(|tick| tick.account_id == slot) {
            Some(tick) => tick.drives += 1,
            None => report.paper.push(PaperTickReport {
                account_id: slot,
                drives: 1,
                ..PaperTickReport::default()
            }),
        }
        // O-30 safety audit 6: the unobservable market is over — sent, or refused for another
        // reason — and so is its escalation.
        let unobserved = matches!(
            &result,
            Err(HostError::Contract(reason)) if *reason == super::PREFLIGHT_UNOBSERVED
        );
        if !unobserved {
            self.papers[paper]
                .venue
                .withdraw_escalation(intent_id, super::PREFLIGHT_UNOBSERVED);
        }
        match result {
            Ok(()) => {
                self.unobserved.remove(intent_id);
            }
            Err(HostError::Contract(reason)) => {
                let refusal = refused_drive(host, intent_id, reason);
                if let Some(escalation) = self.note_unobserved(
                    intent_id,
                    reason,
                    &refusal.reason,
                    order.handoff.plan.purpose.is_new_risk(),
                    now,
                ) {
                    self.papers[paper].venue.escalate(intent_id, &escalation);
                }
                report.refused.push(refusal);
            }
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }

    /// O-30: `intent_id`, a broker order that adds no risk, went unsent this tick for `why`:
    /// its first such tick in a row starts its clock; `why` is the latest.
    fn hold(
        &mut self,
        host: &HostService,
        intent_id: &str,
        why: &str,
        now: Time,
    ) -> Result<(), DriverError> {
        if let Some(held) = self.held.get_mut(intent_id) {
            held.why = why.to_string();
            return Ok(());
        }
        let instrument = match self.orders.get(intent_id) {
            Some((_, instrument)) => instrument.clone(),
            None => host
                .execution_pair(intent_id)?
                .map(|(_, instrument)| instrument.as_str().to_string())
                .unwrap_or_default(),
        };
        self.held.insert(
            intent_id.to_string(),
            Held {
                since_mono_ns: now.monotonic_ns,
                since_unix_ns: now.unix_ns,
                why: why.to_string(),
                instrument,
            },
        );
        Ok(())
    }

    /// O-30: the broker orders that add no risk held unsent past [`EXITS_HELD_AFTER_NS`] at
    /// `now`, longest-held first — `None` when none is.
    fn exits_held(&self, now: Time) -> Option<crate::service::ExitsHeld> {
        let mut long: Vec<(&String, &Held)> = self
            .held
            .iter()
            .filter(|(_, held)| {
                now.monotonic_ns.saturating_sub(held.since_mono_ns) >= EXITS_HELD_AFTER_NS
            })
            .collect();
        long.sort_by_key(|(intent_id, held)| (held.since_mono_ns, (*intent_id).clone()));
        let (_, oldest) = long.first()?;
        Some(crate::service::ExitsHeld {
            count: u64::try_from(long.len()).unwrap_or(u64::MAX),
            since_unix_ns: oldest.since_unix_ns,
            reason: oldest.why.clone(),
            instruments: long
                .iter()
                .take(3)
                .map(|(_, held)| held.instrument.clone())
                .collect(),
        })
    }

    /// O-30: `intent_id`'s drive was refused with `reason`, `stated` in full: a
    /// [`super::PREFLIGHT_UNOBSERVED`] refusal of an order that adds no risk is timed from its
    /// first in a row, and past [`UNOBSERVED_ESCALATE_AFTER_NS`] returns the operator's
    /// sentence the venue lists it under (`manual_intervention`). New risk waits for its
    /// market unescalated; any other refusal ends the run.
    fn note_unobserved(
        &mut self,
        intent_id: &str,
        reason: &str,
        stated: &str,
        new_risk: bool,
        now: Time,
    ) -> Option<String> {
        if reason != super::PREFLIGHT_UNOBSERVED || new_risk {
            self.unobserved.remove(intent_id);
            return None;
        }
        let since = *self
            .unobserved
            .entry(intent_id.to_string())
            .or_insert(now.monotonic_ns);
        (now.monotonic_ns.saturating_sub(since) >= UNOBSERVED_ESCALATE_AFTER_NS).then(|| {
            format!(
                "{stated} — an order that adds no risk has waited over a minute for its \
                 market: an operator decides"
            )
        })
    }

    /// A paper pair's truth from its venue's balance answer
    /// (`KisPaperVenue::observe`): restated through `reconcile_execution`, or
    /// left due while an order works on the pair or the broker's balance has
    /// not caught up with the pair's last send or fill.
    fn reconcile_paper(
        &mut self,
        host: &mut HostService,
        now: Time,
        key: &(String, String),
        paper: usize,
        report: &mut DriverReport,
    ) -> Result<bool, DriverError> {
        let Some(pair) = self.pairs.get(key) else {
            return Ok(false);
        };
        let instrument = pair.instrument.clone();
        let book = host.account_book(&key.0, now.unix_ns.saturating_sub(PAPER_SEAT_WINDOW_NS))?;
        let Some(mut observation) = self.papers[paper].venue.observe(
            &instrument,
            &book,
            now.unix_ns,
            RECONCILE_VALIDITY_NS,
        ) else {
            report.reconcile_deferred += 1;
            return Ok(false);
        };
        if host
            .snapshot()
            .unacked_frames
            .saturating_add(reconcile_frames(&observation))
            > EXECD_OUTSTANDING_FRAMES
        {
            report.reconcile_deferred += 1;
            return Ok(false);
        }
        observation.observation_id = format!(
            "paper-reconcile:{}:{}:{}",
            key.0,
            instrument.as_str(),
            observation.observed_at_ns
        );
        // (`reconcile_live` restates a live pair the same way.)
        let observation_id = observation.observation_id.clone();
        let market = self.market_of(&key.0);
        match host.reconcile_execution(observation, now) {
            Ok(()) => {
                if let Some(pair) = self.pairs.get_mut(key) {
                    if let (Some(market), Some(previous)) = (market, pair.reconciled_mono_ns) {
                        report
                            .revisits
                            .push((market, now.monotonic_ns.saturating_sub(previous)));
                    }
                    pair.reconciled_mono_ns = Some(now.monotonic_ns);
                    pair.dirty = false;
                }
                report.reconciled.push(Reconciled {
                    account_id: key.0.clone(),
                    instrument_id: instrument.as_str().to_string(),
                    observation_id,
                });
                Ok(true)
            }
            Err(error @ (HostError::Contract(_) | HostError::Ipc(_))) => {
                report.reconcile_refused.push(ReconcileRefusal {
                    account_id: key.0.clone(),
                    instrument_id: instrument.as_str().to_string(),
                    reason: match error {
                        HostError::Contract(reason) => reason.to_string(),
                        other => other.to_string(),
                    },
                });
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    // ─────────────────────────────────────────────── the live venues

    /// Each live venue's news (module doc, "Live venues"): seats execd's
    /// orders at the first tick, takes the fill steps and refusals its order
    /// rows bring, resolves every order in `UNKNOWN_RECOVERY` only from the
    /// key's answer or a unique list match, restates a working order from its
    /// row when the steps cannot say, sends the account's cash to the runtime,
    /// and keeps the account's backup stops. A live venue's own trouble never
    /// fails the tick; only a durable failure does.
    fn process_live(
        &mut self,
        host: &mut HostService,
        now: Time,
        report: &mut DriverReport,
    ) -> Result<(), DriverError> {
        for live in 0..self.lives.len() {
            let account = self.lives[live].venue.account_id().to_string();
            let mut tick = PaperTickReport {
                account_id: account.clone(),
                ..PaperTickReport::default()
            };
            let book =
                host.account_book(&account, now.unix_ns.saturating_sub(PAPER_SEAT_WINDOW_NS))?;
            if !self.lives[live].seated {
                // The day's new risk is rebuilt from execd's own send attempts
                // (HIGH-3): every BUY that left counts against the daily cap,
                // dated by the journal's send instant — the runtime's date for
                // the same send (G3 8th A-2, carry-over 4).
                let mut attempts = Vec::new();
                let mut sent_at = std::collections::BTreeMap::new();
                for booked in &book {
                    if booked.handoff.order.side() != stock_position::Side::Buy {
                        continue;
                    }
                    let intent = booked.handoff.order.intent_id();
                    if let Some(attempt) = host.broker_attempt(intent)? {
                        attempts.push(attempt);
                    }
                    if let Some(at_ns) = host.sent_at(intent)? {
                        sent_at.insert(intent.to_string(), at_ns);
                    }
                }
                self.lives[live]
                    .venue
                    .seat(&book, &attempts, &sent_at, now.unix_ns);
                // The backup-stop ledger (CRIT-1): a ledger that does not read
                // seats nothing, and the venue then writes no conditional.
                match host.backup_stops(&account) {
                    Ok(rows) => self.lives[live].venue.seat_backups(rows, now.unix_ns),
                    Err(HostError::Contract(reason)) => {
                        tick.faults.push(format!("backup ledger: {reason}"));
                    }
                    Err(error) => return Err(error.into()),
                }
                self.lives[live].seated = true;
            }
            for booked in &book {
                self.register(&account, booked.handoff.order.instrument_id().clone());
            }
            // Safety audit #6 MED-2, #7 F3: when the runtime last renewed the
            // take-profit lease — a ping carrying a newly steered tick of
            // management's, not the pipe being up — what the venue's poll
            // judges a take-profit touch order's lease on.
            self.lives[live]
                .venue
                .note_runtime_renewal(host.runtime_steered_at(), now.unix_ns);
            let poll = self.lives[live].venue.poll(&book, now.unix_ns);
            tick.orphans += poll.orphans;
            tick.anomalies.extend(poll.anomalies);
            for fill in poll.fills {
                self.apply_live(
                    host,
                    now,
                    live,
                    &fill.intent_id,
                    &fill.event_id,
                    fill.event,
                    &mut tick,
                )?;
            }
            for (intent, event) in poll.refusals {
                let id = format!("toss-refused:{intent}");
                self.apply_live(host, now, live, &intent, &id, event, &mut tick)?;
            }
            for booked in &book {
                if booked.record.state().is_terminal() {
                    continue;
                }
                let intent = booked.handoff.order.intent_id();
                let Some(current) = host.execution_order(intent)? else {
                    continue;
                };
                match current.record.state() {
                    OrderState::UnknownRecovery => {
                        self.live_unknown(host, now, live, &current, &mut tick)?;
                    }
                    state
                        if !state.is_terminal()
                            && !matches!(state, OrderState::Intent | OrderState::Preflight) =>
                    {
                        self.live_working(host, now, live, &current, &mut tick)?;
                    }
                    _ => {}
                }
            }
            let cash = self.lives[live].venue.cash_observation(now.unix_ns);
            if self.lives[live].venue.cash_due(&cash) {
                match host.publish_broker_cash(cash.clone(), now) {
                    Ok(true) => {
                        self.lives[live].venue.note_published(&cash);
                        self.lives[live].venue.clear_fault(FAULT_CASH);
                        tick.cash_published = true;
                    }
                    Ok(false) => {}
                    Err(HostError::Contract(reason)) => {
                        self.lives[live].venue.note_fault(
                            FAULT_CASH,
                            "execd refused the broker cash observation: the runner's copy ages",
                        );
                        tick.faults.push(format!("cash: {reason}"));
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            if let Some(lots) = self.lives[live].protection.clone() {
                // 8th audit part B: the ledger's begun share actions of each
                // instrument the lots hold are stated to the venue before the
                // sync holds the lots' rebases against them.
                let outcomes =
                    sync_live_backups(&mut self.lives[live].venue, host, &account, &lots, now);
                report.backup_stops.extend(outcomes);
            }
            self.lives[live].status = Some(self.lives[live].venue.status(&book, now.unix_ns));
            report.live.push(tick);
        }
        // Safety audit #7 F1: the backup stops the live venues wait to place
        // again after a touch order of theirs ended — the venue-side flag a
        // draining execd holds on, at most `LIVE_BUY_CANCEL_GRACE`.
        let waits = self
            .lives
            .iter()
            .flat_map(|slot| slot.venue.backup_restore_waits())
            .collect();
        host.note_backup_restore_pending(waits, now);
        Ok(())
    }

    /// One live order in `UNKNOWN_RECOVERY` (`TossLiveVenue::match_unknown`).
    fn live_unknown(
        &mut self,
        host: &mut HostService,
        now: Time,
        live: usize,
        current: &BookedOrder,
        tick: &mut PaperTickReport,
    ) -> Result<(), DriverError> {
        let intent = current.handoff.order.intent_id();
        let Some(attempt) = host.broker_attempt(intent)? else {
            return Ok(());
        };
        let gate = self.reask_gate(live, current);
        match self.lives[live]
            .venue
            .match_unknown(&attempt, current, gate, now.unix_ns)
        {
            UnknownVerdict::Resolved(resolution) => {
                match host.resolve_broker_unknown(intent, &resolution, now) {
                    Ok(()) => {
                        tick.unknown_resolved += 1;
                        self.touch(&current.handoff.order);
                    }
                    Err(HostError::Contract(reason)) => {
                        tick.events_refused.push(format!("{intent}: {reason}"));
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            UnknownVerdict::Pending(_) => tick.unknown_pending += 1,
            UnknownVerdict::ManualIntervention(reason) => {
                tick.unknown_manual.push(format!("{intent}: {reason}"));
            }
        }
        Ok(())
    }

    /// Whether an UNKNOWN live create may be asked again under its key now
    /// (CRIT-3): a protective order always may; one that adds risk only on a
    /// clear kill (the account's and the order's scoped ones, read now) and an
    /// account that is ON now — the re-ask may be the first send that reaches
    /// the broker. What adds risk is judged as the venue's caps judge it
    /// (`TossLiveVenue::admit_planned`, safety audit LOW (d)): every `BUY` of a
    /// cash account, whatever its purpose label, and any new-risk purpose
    /// (re-audit 6a).
    fn reask_gate(&self, live: usize, current: &BookedOrder) -> ReaskGate {
        let adds_risk = current.handoff.order.side() == stock_position::Side::Buy
            || current.handoff.plan.purpose.is_new_risk();
        if !adds_risk {
            return ReaskGate::Open;
        }
        let order = &current.handoff.order;
        let strategy = current
            .handoff
            .plan
            .intents
            .first()
            .map(|intent| intent.strategy_id().as_str());
        match self
            .kills
            .kill_scoped(order.account_id(), strategy, order.instrument_id().as_str())
        {
            super::KillRead::Clear => {}
            super::KillRead::Engaged => {
                return ReaskGate::Blocked("the kill switch is engaged".to_string());
            }
            super::KillRead::Unreadable(why) => {
                return ReaskGate::Blocked(format!("the kill switch does not read: {why}"));
            }
        }
        let (_, read) = self.lives[live].venue.approval_evidence();
        if read.is_on() {
            ReaskGate::Open
        } else {
            ReaskGate::Blocked(format!("the account is not ON ({})", read.code()))
        }
    }

    /// One working live order (`TossLiveVenue::check_working`).
    fn live_working(
        &mut self,
        host: &mut HostService,
        now: Time,
        live: usize,
        current: &BookedOrder,
        tick: &mut PaperTickReport,
    ) -> Result<(), DriverError> {
        let intent = current.handoff.order.intent_id();
        match self.lives[live].venue.check_working(current, now.unix_ns) {
            WorkingVerdict::Fine => {}
            WorkingVerdict::Waiting(_) => tick.rows_waiting += 1,
            WorkingVerdict::Resolve(resolution) => {
                match host.resolve_broker_row(intent, &resolution, now) {
                    Ok(()) => {
                        tick.rows_resolved += 1;
                        self.touch(&current.handoff.order);
                    }
                    Err(HostError::Contract(reason)) => {
                        self.lives[live].venue.require_row(intent);
                        tick.events_refused.push(format!("{intent}: {reason}"));
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            WorkingVerdict::Hold(reason) => match host.hold_broker_unknown(intent, &reason, now) {
                Ok(()) => {
                    tick.held_unknown.push(format!("{intent}: {reason}"));
                    self.touch(&current.handoff.order);
                }
                Err(HostError::Contract(refusal)) => {
                    tick.events_refused.push(format!("{intent}: {refusal}"));
                }
                Err(error) => return Err(error.into()),
            },
        }
        Ok(())
    }

    /// Takes one broker event of a live order, judged against execd's record
    /// first (`apply_paper`'s rule): a step the order cannot take is left to
    /// its row; a refusal of an order in `UNKNOWN_RECOVERY` names it.
    #[allow(clippy::too_many_arguments)]
    fn apply_live(
        &mut self,
        host: &mut HostService,
        now: Time,
        live: usize,
        intent_id: &str,
        event_id: &str,
        event: OrderEvent,
        tick: &mut PaperTickReport,
    ) -> Result<(), DriverError> {
        let Some(order) = host.execution_order(intent_id)? else {
            tick.events_refused
                .push(format!("{intent_id}: execd holds no such order"));
            return Ok(());
        };
        if order.record.state() == OrderState::UnknownRecovery {
            match event {
                OrderEvent::Rejected { reason } => {
                    self.refused_unknown(host, now, &order, &reason, tick)?;
                }
                other => tick.events_refused.push(format!(
                    "{intent_id}: {other:?} of an order awaiting reconciliation"
                )),
            }
            return Ok(());
        }
        if let Err(error) = stock_execution::reduce_order(&order.record, &event) {
            if working_order(order.record.state()) {
                self.lives[live].venue.require_row(intent_id);
            }
            tick.events_refused.push(format!("{intent_id}: {error}"));
            return Ok(());
        }
        match host.intake_execution(event_id, intent_id, event, now, CrashPoint::None) {
            Ok(()) => tick.events_applied += 1,
            Err(HostError::Contract(reason)) => {
                tick.events_refused.push(format!("{intent_id}: {reason}"));
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
        self.touch(&order.handoff.order);
        Ok(())
    }

    /// Drives one live intent through `HostService::drive_live_execution`:
    /// preflight on the market's Shadow tape and the venue's account answer,
    /// the account's ON evidence as the venue reads it now, one send. An
    /// account answer the venue cannot state degrades the venue and drives
    /// nothing — the tick goes on.
    fn drive_live_venue(
        &mut self,
        host: &mut HostService,
        now: Time,
        intent_id: &str,
        live: usize,
        report: &mut DriverReport,
    ) -> Result<bool, DriverError> {
        report.drives += 1;
        let Some(tape) = self.tape_of_live(live) else {
            report.refused.push(DriveRefusal {
                intent_id: intent_id.to_string(),
                reason: "the live venue has no Shadow tape".to_string(),
            });
            return Ok(true);
        };
        let Some(order) = host.execution_order(intent_id)? else {
            return Ok(true);
        };
        let account = order.handoff.order.account_id().to_string();
        let book = host.account_book(&account, now.unix_ns.saturating_sub(PAPER_SEAT_WINDOW_NS))?;
        let seq = host.execution_event_seq()?;
        let lots = match self.lot_cache.get(&account) {
            Some((at, lots)) if *at == seq => lots.clone(),
            _ => {
                let lots = host.lot_revisions(&account)?;
                self.lot_cache.insert(account.clone(), (seq, lots.clone()));
                lots
            }
        };
        let observed = match self.lives[live]
            .venue
            .account_snapshot(&book, lots, now.unix_ns)
        {
            Ok(observed) => {
                self.lives[live].venue.clear_fault(FAULT_ACCOUNT);
                observed
            }
            Err(error) => {
                self.lives[live].venue.note_fault(
                    FAULT_ACCOUNT,
                    "the live account answer cannot be stated: nothing is driven",
                );
                report.refused.push(DriveRefusal {
                    intent_id: intent_id.to_string(),
                    reason: format!("the live account answer cannot be stated: {error}"),
                });
                return Ok(true);
            }
        };
        let capability = self.lives[live].venue.order_capability().is_ok();
        let lot_size = self.lives[live].venue.lot_size();
        if matches!(
            order.record.state(),
            OrderState::Intent | OrderState::Preflight
        ) {
            report.intents_driven += 1;
        }
        let (approval, _) = self.lives[live].venue.approval_evidence();
        // T2.4: a protective sell while the ON does not hold, on a pair
        // execd's own live orders never filled (a reset state), proves its
        // holding from the venue's fresh broker answer and the runtime's lots
        // — or is refused by name, before anything could leave.
        let unsent = matches!(
            order.record.state(),
            OrderState::Intent | OrderState::Preflight
        );
        let reducing = order.handoff.order.side() == stock_position::Side::Sell
            && !order.handoff.plan.purpose.is_new_risk();
        let own_filled = if unsent && reducing && !approval.is_complete() {
            host.live_pair_filled(&account, order.handoff.order.instrument_id().as_str())?
        } else {
            true
        };
        let approval = match live_holding_evidence(
            &self.lives[live].venue,
            self.lives[live].protection.as_deref(),
            &order.handoff.order,
            order.handoff.plan.purpose,
            unsent,
            own_filled,
            approval,
            now.unix_ns,
            RECONCILE_VALIDITY_NS,
        ) {
            Ok(approval) => approval,
            Err(deny) => {
                let mut refusing = RefusingBroker {
                    venue: stock_execution::BrokerVenue::Toss,
                    deny,
                };
                let mut view = LivePreflight::new(
                    &self.venues.venues[tape].adapter,
                    observed,
                    capability,
                    lot_size,
                );
                let refusal = stock_execution::ApprovalEvidence::none();
                let result = host.drive_live_execution(
                    intent_id,
                    &mut view,
                    &mut refusing,
                    &refusal,
                    now,
                    CrashPoint::None,
                );
                match result {
                    Ok(()) => {}
                    Err(HostError::Contract(reason)) => report.refused.push(DriveRefusal {
                        intent_id: intent_id.to_string(),
                        reason: format!("{LIVE_HOLDING_UNPROVEN}: {reason}"),
                    }),
                    Err(error) => return Err(error.into()),
                }
                return Ok(true);
            }
        };
        // Finding 7: the order's confirmHighValueOrder follows its plan's
        // origin (`toss_venue::confirm_high_value`), noted before the send.
        self.lives[live]
            .venue
            .note_origin(intent_id, super::toss_venue::order_origin(&order));
        let mut view = LivePreflight::new(
            &self.venues.venues[tape].adapter,
            observed,
            capability,
            lot_size,
        );
        let result = host.drive_live_execution(
            intent_id,
            &mut view,
            &mut self.lives[live].venue,
            &approval,
            now,
            CrashPoint::None,
        );
        self.touch(&order.handoff.order);
        match report
            .live
            .iter_mut()
            .find(|tick| tick.account_id == account)
        {
            Some(tick) => tick.drives += 1,
            None => report.live.push(PaperTickReport {
                account_id: account,
                drives: 1,
                ..PaperTickReport::default()
            }),
        }
        // O-30 safety audit 5: as the paper venue's — and a live escalation left standing holds
        // `LIVE_ENABLE` back.
        let unobserved = matches!(
            &result,
            Err(HostError::Contract(reason)) if *reason == super::PREFLIGHT_UNOBSERVED
        );
        if !unobserved {
            self.lives[live]
                .venue
                .withdraw_escalation(intent_id, super::PREFLIGHT_UNOBSERVED);
        }
        match result {
            Ok(()) => {
                self.unobserved.remove(intent_id);
            }
            Err(HostError::Contract(reason)) => {
                let refused = refused_drive(host, intent_id, reason);
                if let Some(escalation) = self.note_unobserved(
                    intent_id,
                    reason,
                    &refused.reason,
                    order.handoff.plan.purpose.is_new_risk(),
                    now,
                ) {
                    self.lives[live].venue.escalate(intent_id, &escalation);
                }
                report.refused.push(refused);
            }
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }

    /// A live pair's truth from its venue's holdings answer
    /// (`TossLiveVenue::observe`), restated through `reconcile_execution`, or
    /// left due while an order works on the pair or the holdings have not
    /// caught up with its last send or fill.
    fn reconcile_live(
        &mut self,
        host: &mut HostService,
        now: Time,
        key: &(String, String),
        live: usize,
        report: &mut DriverReport,
    ) -> Result<bool, DriverError> {
        let Some(pair) = self.pairs.get(key) else {
            return Ok(false);
        };
        let instrument = pair.instrument.clone();
        let book = host.account_book(&key.0, now.unix_ns.saturating_sub(PAPER_SEAT_WINDOW_NS))?;
        let Some(mut observation) =
            self.lives[live]
                .venue
                .observe(&instrument, &book, now.unix_ns, RECONCILE_VALIDITY_NS)
        else {
            report.reconcile_deferred += 1;
            return Ok(false);
        };
        if host
            .snapshot()
            .unacked_frames
            .saturating_add(reconcile_frames(&observation))
            > EXECD_OUTSTANDING_FRAMES
        {
            report.reconcile_deferred += 1;
            return Ok(false);
        }
        observation.observation_id = format!(
            "live-reconcile:{}:{}:{}",
            key.0,
            instrument.as_str(),
            observation.observed_at_ns
        );
        let observation_id = observation.observation_id.clone();
        let market = self.market_of(&key.0);
        match host.reconcile_execution(observation, now) {
            Ok(()) => {
                if let Some(pair) = self.pairs.get_mut(key) {
                    if let (Some(market), Some(previous)) = (market, pair.reconciled_mono_ns) {
                        report
                            .revisits
                            .push((market, now.monotonic_ns.saturating_sub(previous)));
                    }
                    pair.reconciled_mono_ns = Some(now.monotonic_ns);
                    pair.dirty = false;
                }
                report.reconciled.push(Reconciled {
                    account_id: key.0.clone(),
                    instrument_id: instrument.as_str().to_string(),
                    observation_id,
                });
                Ok(true)
            }
            Err(error @ (HostError::Contract(_) | HostError::Ipc(_))) => {
                report.reconcile_refused.push(ReconcileRefusal {
                    account_id: key.0.clone(),
                    instrument_id: instrument.as_str().to_string(),
                    reason: match error {
                        HostError::Contract(reason) => reason.to_string(),
                        other => other.to_string(),
                    },
                });
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }
}
