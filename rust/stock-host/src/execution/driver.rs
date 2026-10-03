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
//!    `HostService::reconcile_venue` — the `reconcile_execution` path that
//!    writes execd's truth and sends `Wire::ExecutionTruth` to the runtime
//!    (an answer that only repeats the one the runtime holds goes as a
//!    renewal, many to a frame: `Wire::ExecutionTruthRenewal`, flushed at the
//!    end of the tick once due),
//!    with the venue's three-arm results at hand for an order the answer
//!    seals. First, the pair of every new intent this tick is about to drive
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
//! # One venue per market
//!
//! A driver holds one venue and its tape per market ([`ExecdDriver::new`],
//! [`ExecdDriver::with_venue`]): each books its own market's accounts — the
//! KR and US accounts are independent books (`STRATEGY.md` §1) — and prices
//! on its own market's tape. Every call the chain makes is routed to the
//! venue of the order's market: `preflight` by the handoff's account, the
//! rest by the order's account, which each venue declares; a truth answer
//! comes from the venue of the pair's account. A driver of one venue routes
//! everything to it, as it always did, and that venue answers for an account
//! or a market it does not trade exactly as it would alone. With several, an
//! account no venue books has no venue: its calls are refused and it is not
//! watched.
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
//! tick the driver seats back the three-arm results of every sealed order
//! (`HostService::shadow_results`), lets the feed rebuild the tape up to `now`,
//! and seats every order execd holds with its plan, its lot attribution and its
//! submission instant (`HostService::execution_book`,
//! `ShadowExecutionAdapter::restore_order`), so the venue's `ALL_ORDERS` answer
//! names every order again, its account book adds up to what it was, and a
//! working order is re-priced exactly as the uninterrupted venue would have
//! priced it.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_execution::{FillAllocator, OrderEvent, OrderIntent, OrderRecord};

use super::market_feed::{FeedAdvance, FeedError, ShadowMarketFeed};
use super::{
    ArmResults, BookReconcile, CrashPoint, ExecutionAdapter, IntentHandoff, PreflightInput,
    ShadowExecutionAdapter,
};
use crate::service::{HostError, HostService, Time};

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

/// What one [`ExecdDriver::tick`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DriverReport {
    /// Three-arm results of sealed orders restored into the venue (first tick
    /// only).
    pub restored: usize,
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
}

/// The venues of a driver, in market order, never empty, and the market of
/// every account they book (module doc, "One venue per market").
struct Venues {
    venues: Vec<Venue>,
    accounts: BTreeMap<String, MarketId>,
}

impl Venues {
    /// The index of `market`'s venue — the only venue's, for a driver of one.
    fn of_market(&self, market: MarketId) -> Option<usize> {
        if let [_] = self.venues.as_slice() {
            return Some(0);
        }
        self.venues
            .iter()
            .position(|venue| venue.adapter.market() == market)
    }

    /// The index of the venue that books `account_id` — the only venue's,
    /// for a driver of one.
    fn of_account(&self, account_id: &str) -> Option<usize> {
        if let [_] = self.venues.as_slice() {
            return Some(0);
        }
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
        let market = handoff.account().market();
        if self
            .venues
            .venues
            .iter()
            .any(|venue| venue.adapter.market() == market)
        {
            self.seen.order = Some((
                handoff.order.account_id().to_owned(),
                handoff.order.instrument_id().clone(),
            ));
        }
        let index = self
            .venues
            .of_market(market)
            .ok_or_else(|| format!("no shadow venue trades {}", market.code()))?;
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

    fn shadow_results(&self, intent_id: &str) -> Option<&ArmResults> {
        self.venues
            .venues
            .iter()
            .find_map(|venue| venue.adapter.shadow_results(intent_id))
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
        },
    );
    Ok(())
}

/// The execd loop body for the Shadow venues, one per market.
pub struct ExecdDriver {
    venues: Venues,
    pairs: BTreeMap<(String, String), Pair>,
    /// The runner's HOT demand, as pairs ([`ExecdDriver::set_demand`]).
    demand: BTreeSet<(String, String)>,
    /// Account and instrument of every order the probe saw, by intent.
    orders: BTreeMap<String, (String, String)>,
    /// The last pair the due pass reconciled; the next pass starts after it.
    cursor: Option<(String, String)>,
    restored: bool,
    seated: bool,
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
            pairs: BTreeMap::new(),
            demand: BTreeSet::new(),
            orders: BTreeMap::new(),
            cursor: None,
            restored: false,
            seated: false,
        })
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
        add_venue(&mut self.venues, venue, feed, accounts)?;
        Ok(self)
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
        let Ok(venue) = self.venues.account_venue(account_id) else {
            return false;
        };
        venue.feed.register(instrument.clone());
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
        let mut demand = BTreeSet::new();
        for (account_id, instrument) in pairs {
            if self.venues.of_account(&account_id).is_none() {
                continue;
            }
            let key = (account_id.clone(), instrument.as_str().to_string());
            self.register(&account_id, instrument);
            demand.insert(key);
        }
        self.demand = demand;
        self.demand.len()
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
        let mut scope: BTreeSet<(String, String)> = self
            .pairs
            .iter()
            .filter(|(key, pair)| pair.standing || pair.dirty || self.demand.contains(*key))
            .map(|(key, _)| key.clone())
            .collect();
        for venue in &self.venues.venues {
            scope.extend(
                venue
                    .adapter
                    .booked_pairs()
                    .into_iter()
                    .filter(|key| self.pairs.contains_key(key)),
            );
        }
        scope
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
        let book = if self.restored && self.seated {
            Vec::new()
        } else {
            host.execution_book()?
        };
        if !self.restored {
            // Each triple goes back to the venue of its order's account.
            let accounts: BTreeMap<&str, &str> = book
                .iter()
                .map(|order| {
                    (
                        order.handoff.order.intent_id(),
                        order.handoff.order.account_id(),
                    )
                })
                .collect();
            for arms in host.shadow_results()? {
                let venue = self.venue_for_intent(&accounts, arms.intent_id())?;
                self.venues.venues[venue].adapter.restore(arms)?;
                report.restored += 1;
            }
            self.restored = true;
        }
        for venue in &mut self.venues.venues {
            venue.adapter.note_instant(now.unix_ns);
            let advance = venue.feed.advance(&mut venue.adapter, now)?;
            report.feed.absorb(advance);
        }
        if !self.seated {
            // After the tape: an order the old process lost track of is
            // re-derived on the tape up to `now`.
            for order in &book {
                let index = self
                    .venues
                    .of_account(order.handoff.order.account_id())
                    .ok_or_else(|| DomainError::InvalidField {
                        field: "execution_book".to_string(),
                        reason: format!(
                            "{} is an order of account {}, which no shadow venue books",
                            order.handoff.order.intent_id(),
                            order.handoff.order.account_id()
                        ),
                    })?;
                self.venues.venues[index]
                    .adapter
                    .restore_order(order, now.unix_ns)?;
                report.restored_orders += 1;
            }
            self.seated = true;
        }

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
            if self.venues.of_account(&account_id).is_none()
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

        let mut halted = false;
        for intent_id in known.iter().chain(new.iter()) {
            if halted
                || report.drives >= MAX_DRIVES_PER_TICK
                || host.snapshot().unacked_frames > OUTBOX_BUDGET
            {
                report.deferred += 1;
                continue;
            }
            halted = !self.drive(host, now, intent_id, &mut report)?;
        }
        // Working orders last: a poll's news can wait a tick, a new exit cannot.
        if !halted {
            for intent_id in host.progress_queue(now)? {
                if report.drives >= MAX_DRIVES_PER_TICK
                    || host.snapshot().unacked_frames > OUTBOX_BUDGET
                    || !self.drive(host, now, &intent_id, &mut report)?
                {
                    break;
                }
            }
        }
        // Confirmations this tick or an earlier one queued as renewals go out
        // once the oldest has waited its interval (`RENEWAL_FLUSH_NS`).
        host.flush_truth_renewals(now)?;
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
        for order in book {
            let intent = order.record.intent();
            if order.record.order_id().is_some()
                && self.venues.of_account(intent.account_id()).is_none()
            {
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

    /// The venue of the order `intent_id` names, by its account in `accounts`
    /// (intent → account, from execd's book) — the only venue's, for a
    /// driver of one.
    fn venue_for_intent(
        &self,
        accounts: &BTreeMap<&str, &str>,
        intent_id: &str,
    ) -> Result<usize, DomainError> {
        let found = match accounts.get(intent_id) {
            Some(account) => self.venues.of_account(account),
            None if self.venues.venues.len() == 1 => Some(0),
            None => None,
        };
        found.ok_or_else(|| DomainError::InvalidField {
            field: "shadow_results".to_string(),
            reason: format!("{intent_id} has a three-arm result and no venue that booked it"),
        })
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
            Err(HostError::Contract(reason)) => report.refused.push(DriveRefusal {
                intent_id: intent_id.to_string(),
                reason: reason.to_string(),
            }),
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
        let scope = self.reconcile_scope();
        report.reconcile_scope = scope.len();
        let keys: Vec<(String, String)> = scope.into_iter().collect();
        let start = self
            .cursor
            .as_ref()
            .map_or(0, |cursor| keys.partition_point(|key| key <= cursor));
        // Draining: no new risk is admitted any more and the runtime is on its
        // way out, so a routine restatement would only leave a frame nobody
        // acknowledges. A pair the venue answered for is still restated.
        let draining =
            host.snapshot().lifecycle_state == stock_runtime::lifecycle::ServiceState::Draining;
        let mut done = 0;
        for key in keys[start..].iter().chain(keys[..start].iter()) {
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
                self.cursor = Some(key.clone());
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
            return Ok(false);
        }
        observation.observation_id = observation_id(account_id, &instrument, now.unix_ns, index);
        let observation_id = observation.observation_id.clone();
        // Through the venue: an order this answer seals at execd (one the
        // venue re-derived after a restart) takes the venue's three-arm result
        // in the same transaction.
        match host.reconcile_venue(observation, &self.venues.venues[venue].adapter, now) {
            Ok(()) => {
                if let Some(pair) = self.pairs.get_mut(key) {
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
            Err(HostError::Contract(reason)) => {
                if let Some(pair) = self.pairs.get_mut(key) {
                    pair.dirty = true;
                }
                report.reconcile_refused.push(ReconcileRefusal {
                    account_id: account_id.clone(),
                    instrument_id: instrument.as_str().to_string(),
                    reason: reason.to_string(),
                });
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }
}
