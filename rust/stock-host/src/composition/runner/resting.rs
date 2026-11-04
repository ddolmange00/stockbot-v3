//! The planning pass (FIX-1021 A3, 정민님 2026-10-21 "애초에 시나리오 세우고 주문 걸어두는거
//! 아니야?" · "그냥 지정가 걸어두면 사지는거 아니냐"): an entry whose kind rests
//! (`plan::EntryKind::Resting` — pull-limit, pull-reclaim, reversal, retest, breakout-pullback)
//! is placed ahead as a `DAY` limit at its scenario's `E` and left to the exchange; nothing
//! re-decides it per tick.
//!
//! # When
//!
//! On every deciding tick inside its market's entry window — the pre-open order window
//! (`extended_hours::pre_open_window`: KR from [`KR_BATCH_LEAD_NS`] before its regular open, 08:45 —
//! after the morning's D1 and main scan and the AI selection that reads them; the US from
//! [`US_BATCH_LEAD_NS`] before its
//! regular open — 2026-10-28, the evening batch after the story run and the grade fill, 정민님 17:2x;
//! the limit rests for the opening auction) and the regular session until a minute before its end — each candidate is
//! judged once per session and scenario revision per account ([`PassSeen`]): the first tick of the
//! window is the day's batch, a scenario made or revised later is judged the tick it appears. A
//! `DAY` limit dies with its session (the clock withdraws it a minute before the close,
//! `ENTRY_WINDOW_CLOSED`, and the candidate goes back to `WATCH`): the next session's batch places
//! it again while its scenario lives. A refusal waits for the next session or revision — except
//! the account's broker truth or its link's room (`TRUTH_*`, `OUTBOX_BACKPRESSURE`) and an account
//! not ready, which the next tick judges again (`Runner::mark_pass_judged`).
//!
//! FIX-1025 D6 (§2 D9), the gap-down check before the open: inside its span (KR 08:55, the US
//! 09:25 ET, `extended_tape::open_check_due`) a candidate not placed yet whose instrument's open
//! estimate is fresh (`extended_tape::OPEN_ESTIMATE_MAX_AGE_NS`) and at or under its scenario's
//! `X` — the structure floor below `E`, the level its lot would freeze (`manage`'s
//! `entry_structure_lo`) — is not placed this session (`LADDER_ENTRY_OPEN_GAP_BELOW_X` in
//! [`RestingPass::skipped`], judged for the session and revision): no order goes out to be
//! cancelled, and the candidate keeps waiting. An entry placed earlier is withdrawn by the clock on
//! the same check (ladder w3g). No estimate, a stale one or one on another scale places it as
//! before — the clock records the missing estimate on the placed order (w3n). The estimate is the
//! runner's extended book's (`ExtendedTapeBook::open_estimate`) as the tick's manage step refreshed
//! it just before the pass; the book (and the collector's opening-call poll) reads the instruments
//! of open lots and working orders only, so an instrument with neither has no estimate there and
//! is placed as before.
//!
//! OVERHAUL-1103 D10, the pre-open read ([`pre_open`], on by default — `runner.pre_open`): from
//! the batch (KR 08:45, the US 08:25 ET) to the open each seated candidate is judged on its
//! freshest open estimate (KR NXT's pre-market until the KRX call answers, then the call; the US
//! the pre-market) — at or under `X` it is not placed (the gap check's own code, now from the batch
//! on: before the gap check a hold is judged again every tick — the KRX call may lift it — inside
//! it the hold is the session's), over `X` it is placed at `E` as planned (under `E` the opening
//! auction fills it at about the estimate; the lead's 11-03 measurement found no better action
//! there). A verdict of a fresh read is carried over the minutes its estimate is stale; with none
//! the entry is placed as before. An entry already placed is withdrawn by the clock at the gap
//! check as before (ladder w3g). Each verdict and its read is on the tick line
//! ([`RestingPass::pre_open`]) and on a draft's capital link. The seats are named to the collector
//! and read by the extended book from KR 08:00 / US 08:00 ET ([`Runner::pre_open_seats`]).
//!
//! 2026-11-03 (039200, KR-PAPER-1: a reversal's limit over the market went out at 09:00:18 on the
//! previous session's close and bought a gap at 2.4 % under its `X`), inside the regular session:
//! an entry is placed only on a price of that session — the instrument's latest print
//! (`OHLCV.S1`) or minute (`OHLCV.M1`) since the open — over its `X`. None yet holds it
//! ([`RESTING_SESSION_PRICE_PENDING`]), and so does one at or under `X`
//! ([`RESTING_SESSION_BELOW_X`]); either is judged again the next tick.
//!
//! # Which (정민님 2026-10-21 "C까지 하니까 종목수가 너무 많아지는 것 같다", the sector caps)
//!
//! The market's open candidates waiting for or at their entry (`WATCH`, `ARMED`, `TRIGGERED`,
//! `ORDER_PENDING` — a filled one frees its seat), not parked below the grade floor, whose list
//! grade is one [`RestingPolicy::entry_grades`] admits (the deploy's `runner.entry_grades`, A and B
//! by default — the one set every entry is admitted at, `plan::EntryGrades`; the list preview's
//! grade, the desk's), whose card's playbook rests, ranked by the standing order (`plan::standing_order`:
//! grade, the sector composite, the score — the one the standing capital rank orders by) — those
//! whose `E` is within reach first ([`RESTING_REACH_ATR_MILLI`] of the latest D1 close, 정민님
//! 2026-11-03: a limit 10 % under the market rests unfilled all session while a near one waits),
//! the others after them in that order, an unknown distance with the others — are
//! taken sector by sector (an unclassified name is one `UNCLASSIFIED` bucket under the same caps):
//! the best [`RestingPolicy::plan_per_sector`] keep a planned scenario, and of those the best
//! [`RestingPolicy::resting_per_sector`] rest a limit. Ranks below wait with their scenario and no
//! order; one is promoted at a later batch when a resting seat frees (the candidate above it
//! filled, invalidated or expired). A candidate with no list preview is not placed
//! ([`RestingPass::no_preview`], with why — OVERHAUL-1103 O-20: an instrument no view has shown
//! since a boot takes its preview facts from common truth's view, `Runner::fill_list_view_facts`,
//! so what is left is a view that does not read, a package version not active or a score supply
//! the feature layer refused). The pass selects; it
//! adds no gate on the order's path — the planner judges every draft as any trigger. The pass is a
//! resting kind's one way in: a trigger the scan made this tick of a candidate whose playbook
//! rests but that holds no resting seat (graded out, or past the seats) is released unplanned
//! ([`RESTING_UNSEATED`]), so neither a grade C nor a sixth name of a sector enters by the scan.
//!
//! # How
//!
//! The draft is the trigger the entry machine would make now (`ScanRuntime::resting_draft`: the
//! candidate's latest waiting decision's read set, decided at the tick), the record moved to
//! `TRIGGERED` when the Shadow account plans it, so capital's calls follow as for any trigger.
//! Each account plans its own (FIX-1021 A8): a paper account whose Shadow account ordered, or
//! refused, the same candidate plans it on its own ledger (`plan::own_book`), drafted for it alone
//! ([`Runner::pass_accounts`]); one account's refusal never holds the other's.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::Serialize;
use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::time::Pit4;
use stock_features::OpenEstimate;

use super::super::extended_tape::{OPEN_ESTIMATE_MAX_AGE_NS, open_check_due};

mod pre_open;
use super::super::plan::{
    ENTRY_CLOSE_LEAD_NS, EntryGrades, EntryKind, RESTING_DRAFT, standing_order,
};
use super::super::scan::EntryIntentDraft;
use super::{AccountRead, Runner, TickReport, local_date};
pub(super) use pre_open::PreOpenState;
pub use pre_open::{PreOpenDecision, PreOpenOutcome, PreOpenPhase, PreOpenPolicy};

/// The planning pass's settings (module doc, "Which"): the deploy's `runner.entry_grades` and
/// `runner.resting` (`shadow_config.rs`), one setting each to widen without a rebuild.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RestingPolicy {
    /// The grades every entry is admitted at (FIX-1025 C1): the list grades the pass places, the
    /// planner's gate (`Runner::set_resting_policy` hands them to every account's
    /// `PlanPolicy::entry_grades`) and the runner's grade floor.
    pub entry_grades: EntryGrades,
    /// Per sector, the best-ranked candidates that keep a planned scenario.
    pub plan_per_sector: usize,
    /// Per sector, the best-ranked of those that rest a limit.
    pub resting_per_sector: usize,
    /// Whether a scan trigger of a resting playbook without a resting seat is released unplanned
    /// ([`RESTING_UNSEATED`]) — always in a deployment (no setting reads it); only a test of the
    /// scan's own trigger path turns it off ([`RestingPolicy::keeping_scan_triggers`]).
    pub release_unseated: bool,
    /// OVERHAUL-1103 D10: the pre-open read (module doc; the deploy's `runner.pre_open`).
    pub pre_open: PreOpenPolicy,
    /// OVERHAUL-1103 O-17: the earnings gate's window, markets and AI exception (the deploy's
    /// `runner.earnings`): the runner's reading of every new entry's next event, and the seats.
    pub earnings: stock_strategy::playbook::earnings::EarningsPolicy,
}

/// The candidates per sector that keep a planned scenario by default.
pub const PLAN_PER_SECTOR: usize = 5;
/// The candidates per sector that rest a limit by default.
pub const RESTING_PER_SECTOR: usize = 3;

impl Default for RestingPolicy {
    fn default() -> RestingPolicy {
        RestingPolicy {
            entry_grades: EntryGrades::default(),
            plan_per_sector: PLAN_PER_SECTOR,
            resting_per_sector: RESTING_PER_SECTOR,
            release_unseated: true,
            pre_open: PreOpenPolicy::default(),
            earnings: stock_strategy::playbook::earnings::EarningsPolicy::default(),
        }
    }
}

impl RestingPolicy {
    /// A policy of entry `grades` (each `A`, `B`, `C` or `D`, at least one — [`EntryGrades::new`])
    /// with `resting_per_sector` resting limits among `plan_per_sector` planned scenarios per
    /// sector.
    ///
    /// # Errors
    ///
    /// A grade outside `A`–`D`, none, or more resting than planned.
    pub fn new(
        grades: impl IntoIterator<Item = String>,
        plan_per_sector: usize,
        resting_per_sector: usize,
    ) -> Result<RestingPolicy, String> {
        let entry_grades = EntryGrades::new(grades)?;
        if resting_per_sector > plan_per_sector {
            return Err(format!(
                "runner.resting: {resting_per_sector} resting per sector over {plan_per_sector} \
                 planned"
            ));
        }
        Ok(RestingPolicy {
            entry_grades,
            plan_per_sector,
            resting_per_sector,
            release_unseated: true,
            pre_open: PreOpenPolicy::default(),
            earnings: stock_strategy::playbook::earnings::EarningsPolicy::default(),
        })
    }

    /// This policy with the earnings gate's settings `earnings` (OVERHAUL-1103 O-17).
    #[must_use]
    pub fn with_earnings(
        mut self,
        earnings: stock_strategy::playbook::earnings::EarningsPolicy,
    ) -> RestingPolicy {
        self.earnings = earnings;
        self
    }

    /// This policy with the pre-open read's settings `pre_open` (module doc).
    #[must_use]
    pub fn with_pre_open(mut self, pre_open: PreOpenPolicy) -> RestingPolicy {
        self.pre_open = pre_open;
        self
    }

    /// This policy with the scan's triggers of unseated resting playbooks kept on their own path
    /// (not released): for a test of that path alone, never a deployment.
    #[must_use]
    pub fn keeping_scan_triggers(mut self) -> RestingPolicy {
        self.release_unseated = false;
        self
    }
}

/// What the pass made of one market this tick ([`TickReport::resting`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RestingPass {
    /// The market's code.
    pub market: &'static str,
    /// The candidates in a resting seat, best first.
    pub resting: Vec<String>,
    /// The candidates planned without an order (ranks past the resting seats, within the plan).
    pub planned: Vec<String>,
    /// The drafts the pass made this tick.
    pub drafted: usize,
    /// Candidates whose draft the pass could not make, with why.
    pub skipped: Vec<(String, String)>,
    /// Candidates with no list preview or rank basis: not judged.
    pub no_preview: usize,
    /// OVERHAUL-1103 O-20: each of them with why (`Runner::no_preview_code`).
    pub no_preview_why: Vec<(String, String)>,
    /// Scan triggers of a resting playbook without a resting seat, released unplanned
    /// ([`RESTING_UNSEATED`]).
    pub unseated: Vec<String>,
    /// 2026-10-28 (정민님 "S,A급 종목 골라서"): candidates of a resting playbook whose stock grade
    /// the package does not admit (`entry.stock_grades`, S · A unless declared) — no seat, with
    /// the grade or its cause (`GATE_STOCK_GRADE_NOT_ADMITTED` is the planner's own refusal).
    pub stock_graded_out: Vec<(String, String)>,
    /// DESK-1101 I-4 (정민님 2026-11-01): candidates of a resting playbook the AI selection made
    /// `WATCH` or `REJECT` for the session — no seat, with the verdict's words
    /// (`GATE_AI_NOT_FINAL` is the planner's own refusal, `g19c7`).
    pub ai_graded_out: Vec<(String, String)>,
    /// OVERHAUL-1103 O-17: candidates of a resting playbook held for an announced earnings event
    /// in the window (`GATE_EARNINGS_AHEAD` / `AI_EARNINGS_DEFER` are the planner's own refusals,
    /// `g19c8` / `g19c9`), with the reading's words.
    pub earnings_held: Vec<(String, String)>,
    /// OVERHAUL-1103 O-18 (정민님 2026-11-03): D3 candidates of a package whose new D3 entries read
    /// the D3 filter in the market, on a stock the filter hits — no seat, with the filter's words
    /// (`GATE_D3_FILTER_HIT` is the planner's own refusal, `g19c10`).
    pub d3_filtered_out: Vec<(String, String)>,
    /// OVERHAUL-1103 D10: the pre-open read's verdicts of the seated candidates this tick, each
    /// with its read (module doc; [`pre_open`]).
    pub pre_open: Vec<PreOpenDecision>,
}

/// The why_not marker of a scan trigger the pass released unplanned: its candidate's playbook
/// rests and it holds no resting seat (module doc, "Which").
pub const RESTING_UNSEATED: &str = "CANDIDATE_RESTING_UNSEATED";

/// The why_not marker of a resting entry inside the regular session before any price of that
/// session (module doc, "When"; 2026-11-03): judged again the next tick.
pub const RESTING_SESSION_PRICE_PENDING: &str = "CANDIDATE_RESTING_SESSION_PRICE_PENDING";

/// The why_not marker of a resting entry inside the regular session whose session price is at or
/// under its `X` (module doc, "When"; 2026-11-03): judged again the next tick.
pub const RESTING_SESSION_BELOW_X: &str = "CANDIDATE_RESTING_SESSION_BELOW_X";

/// The release marker of a scan trigger the gap check before the open held (FIX-1025 D6).
const OPEN_GAP_BELOW_X: &str = "LADDER_ENTRY_OPEN_GAP_BELOW_X";

/// The refusal text the runner gives [`Runner::mark_pass_judged`] for a draft the arbitration denied
/// for cash (a capital row has no missing condition of its own).
pub(super) const CASH_SHORT: &str = "CAPITAL_DENY:INSUFFICIENT_CASH";

/// `(account, candidate)` → the session date and scenario revision the account judged it for.
pub(super) type PassSeen = BTreeMap<(String, String), (NaiveDate, u32)>;

/// 2026-10-28 (lead decision, capital starvation): the account's free cash each pass draft was
/// refused for cash on (`INSUFFICIENT_CASH`, `GATE_RANK_RESERVED` — under half its shares, module
/// doc "Which"), by (account, candidate) — the pass drafts it again in the same session and
/// revision once the free cash grew past it; it keeps its seat meanwhile.
pub(super) type CashWaits = BTreeMap<(String, String), i64>;

/// 정민님 2026-10-28 17:2x ("미장 후보는 저녁에 한 번, 넉넉하게" — not crammed into the morning): the US
/// day's batch is computed once after the evening's story run (20:45 KST, readable about 21:00) and
/// the grade fill for the funnel's survivors (about 21:00–21:20): its window opens this long before
/// the regular open — the session calendar's own 09:30 ET, so daylight saving moves it: 08:25 ET =
/// 21:25 KST until 10-31, 22:25 KST from 11-02, as the data jobs' New York clock (`us_task_clock`)
/// — and it is done more than 30 minutes before the open. 65 min [U].
pub const US_BATCH_LEAD_NS: i64 = 65 * 60 * 1_000_000_000;

/// 2026-11-03 (OVERHAUL-1103 O-6): the KR day's batch waits for the session before's board. KRX
/// publishes a session's D1 the next morning (08:15 ingest, `STOCK Ingest D1 KR morning`; first
/// commits of 10-27 to 10-30 all at 08:15), the morning chain and the runner's main scan add and
/// revise candidates until about 08:31, and the AI selection (`STOCK AI select KR morning`, 08:33,
/// deadline 08:44) reads them — a batch at 08:30 placed the day's limits on the session before last
/// and before the AI saw the morning's candidates. 15 minutes before the 09:00 open is 08:45: still
/// inside the opening call (08:30–09:00), so the limits rest for the opening auction as before.
pub const KR_BATCH_LEAD_NS: i64 = 15 * 60 * 1_000_000_000;

/// Whether `now_ns` lies in the part of its market's pre-open order window an entry is planned
/// in (module doc, "When"): KR from [`KR_BATCH_LEAD_NS`] before its regular open (08:45), the US
/// from [`US_BATCH_LEAD_NS`] before its regular open — not from the window's start (KR 08:30, the
/// US pre-market's 04:00 ET). The planner's session gate reads the same
/// (`InstrumentFacts::pre_open_orders`), so no entry is ordered before the batch.
pub(super) fn pre_open_batch(calendar: &dyn MarketCalendar, now_ns: i64) -> bool {
    if !crate::execution::extended_hours::in_pre_open_window(calendar, now_ns) {
        return false;
    }
    let market = calendar.market();
    let lead = match market {
        MarketId::Kr => KR_BATCH_LEAD_NS,
        MarketId::Us => US_BATCH_LEAD_NS,
    };
    let date = stock_data::calendar::session::local_datetime(
        now_ns,
        stock_data::calendar::session::market_tz(market),
    )
    .date_naive();
    crate::execution::extended_hours::pre_open_window(calendar, date)
        .is_some_and(|window| now_ns >= window.close_ns.saturating_sub(lead))
}

/// Whether `calendar`'s market takes an entry at `now_ns` (module doc, "When"): its pre-open batch
/// ([`pre_open_batch`]) or the regular session a minute from its end.
pub(super) fn entry_window(calendar: &dyn MarketCalendar, now_ns: i64) -> bool {
    if pre_open_batch(calendar, now_ns) {
        return true;
    }
    calendar.session_state(now_ns).ok() == Some(SessionState::Regular)
        && calendar
            .session_state(now_ns.saturating_add(ENTRY_CLOSE_LEAD_NS))
            .ok()
            == Some(SessionState::Regular)
}

/// Whether a candidate of list grade `grade` whose card is scored on `playbook` is one the pass
/// places under `policy` (module doc, "Which"): a grade the policy names, a playbook that rests.
pub(super) fn eligible(
    grade: Option<&str>,
    playbook: Option<stock_strategy::playbook::Playbook>,
    policy: &RestingPolicy,
) -> bool {
    grade.is_some_and(|grade| policy.entry_grades.admits_code(grade))
        && playbook
            .and_then(EntryKind::of_playbook)
            .is_some_and(|kind| kind == EntryKind::Resting)
}

/// Whether a stock `graded` so takes a seat in `market` under a package that declares `declared`
/// (`[entry] stock_grades`): the market's admitted grades, the planner's own
/// (`profile::admitted_in_market` — KR adds B beside a package's S·A, 정민님 2026-11-01). 11-02: the
/// seat read the package's S·A alone, so no KR B-graded stock — 28 of the 39 graded KR candidates
/// that day, final ones and rule entries among them — took a seat, while the planner admitted them.
pub(super) fn seat_admits_stock_grade(
    market: MarketId,
    declared: &[stock_strategy::playbook::profile::StockGrade],
    graded: &stock_strategy::playbook::profile::Graded,
) -> bool {
    use stock_strategy::playbook::profile::{admits_stock_grade, admitted_in_market};
    admits_stock_grade(graded, &admitted_in_market(market, declared))
}

/// A ranked candidate's seat in its sector (module doc, "Which").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seat {
    /// It rests a limit.
    Resting,
    /// It keeps its scenario, no order.
    Planned,
    /// Past the plan.
    Out,
}

/// The seats of `sectors` — the ranked candidates' sector keys, best first — under `policy`:
/// per sector the first [`RestingPolicy::resting_per_sector`] rest, the next up to
/// [`RestingPolicy::plan_per_sector`] are planned, the rest are out.
pub(super) fn seats<'a>(
    sectors: impl IntoIterator<Item = &'a str>,
    policy: &RestingPolicy,
) -> Vec<Seat> {
    let mut taken: BTreeMap<&str, usize> = BTreeMap::new();
    sectors
        .into_iter()
        .map(|sector| {
            let place = taken.entry(sector).or_insert(0);
            let seat = if *place < policy.resting_per_sector {
                Seat::Resting
            } else if *place < policy.plan_per_sector {
                Seat::Planned
            } else {
                Seat::Out
            };
            *place += 1;
            seat
        })
        .collect()
}

/// Why an entry at a scenario of `X` = `floor` is not placed at `now`, inside the gap-down
/// check's span (module doc, FIX-1025 D6): `estimate` is fresh and at or under `X`. `None` = placed
/// (stale, not knowable yet, over `X`, another scale).
fn open_gap_below_x(floor: Price, estimate: &OpenEstimate, now: i64) -> Option<String> {
    (estimate.fresh_at(now, OPEN_ESTIMATE_MAX_AGE_NS)
        && estimate.price.scale() == floor.scale()
        && estimate.price.raw() <= floor.raw())
    .then(|| {
        format!(
            "LADDER_ENTRY_OPEN_GAP_BELOW_X: the open estimate {} ({:?}) is at or under X {}: not              placed this session",
            estimate.price.raw(),
            estimate.source,
            floor.raw()
        )
    })
}

/// The instrument's latest price of the session that opened at `open_ns` (module doc, "When"):
/// the newer of its print (`OHLCV.S1`) and its minute (`OHLCV.M1`) that ended after the open (a
/// fact is stamped at its end: one ending at the open is the pre-market's), whose quality and whose
/// capability's state now may be decided on (`HEALTHY`, `DEGRADED` — a tape that stopped reads
/// `STALE`, its last print is no price now); `None` without one.
fn session_price(view: &super::super::truth::TruthView, open_ns: i64) -> Option<Price> {
    let usable = |quality: stock_domain::quality::Quality| {
        matches!(
            quality,
            stock_domain::quality::Quality::Healthy | stock_domain::quality::Quality::Degraded
        )
    };
    [super::PRINTS, super::MINUTES]
        .into_iter()
        .filter_map(|capability| {
            let id = stock_strategy::registry::capability::CapabilityId(capability.to_owned());
            let fact = view.facts.get(&id)?;
            let state = view.capabilities.get(&id)?;
            if !usable(fact.quality) || !usable(state.quality) || fact.occurred_at_ns <= open_ns {
                return None;
            }
            let close = fact.values.get("close")?;
            let close = Price::new(close.raw(), close.scale()).ok()?;
            Some((fact.occurred_at_ns, close))
        })
        .max_by_key(|(at, _)| *at)
        .map(|(_, close)| close)
}

/// One ranked candidate of a market's pass.
struct Ranked {
    id: stock_domain::candidate::CandidateId,
    sector: String,
    revision: u32,
    entry: Option<EntryState>,
    /// The scenario's `X` for the gap-down check (module doc, FIX-1025 D6): its structure floor
    /// below `E`.
    floor: Option<Price>,
    /// `E` within [`RESTING_REACH_ATR_MILLI`] of the latest D1 close (module doc).
    near: bool,
    /// The scenario's `E`.
    entry_price: Price,
}

/// How near the latest D1 close an `E` takes a seat first, in thousandths of the instrument's
/// ATR (정민님 2026-11-03: 1.5 ATR, the candidate band of the desk's list).
pub const RESTING_REACH_ATR_MILLI: u32 = 1_500;

/// Whether `entry` is within [`RESTING_REACH_ATR_MILLI`] of `close` in `atr`; `false` when the
/// distance cannot be read (no close, no positive ATR).
fn within_reach(close: Option<Price>, entry: Price, atr: Option<f64>) -> bool {
    close
        .and_then(|close| super::super::hot_set::atr_milli(close, entry, atr))
        .is_some_and(|milli| milli <= RESTING_REACH_ATR_MILLI)
}

impl Runner {
    /// The planning pass of the tick (module doc): the drafts of the resting limits placed now,
    /// each planned by the accounts [`Runner::pass_accounts`] names for it (by its entry
    /// decision), added to `drafts` — the scan's triggers of the tick. A candidate the scan
    /// triggered keeps its seat and is the scan's draft's, judged as the pass's own: the gap
    /// check before the open, the session's price inside it, and its limit at `E`
    /// ([`RESTING_DRAFT`], never its setup's chase cap — 2026-11-03); one held is released
    /// unplanned with why. One of a resting playbook without a seat is taken out of `drafts` and
    /// released unplanned ([`RESTING_UNSEATED`]). Returns how many drafts it appended (the last
    /// of `drafts`).
    pub(super) fn resting_pass(
        &mut self,
        reads: &[AccountRead],
        at: Pit4,
        drafts: &mut Vec<EntryIntentDraft>,
        report: &mut TickReport,
    ) -> usize {
        let now = at.decision_at_ns();
        self.pass_accounts.clear();
        let drafted: BTreeSet<String> = drafts
            .iter()
            .map(|draft| draft.candidate_id.as_str().to_owned())
            .collect();
        let mut placed_drafts = Vec::new();
        let mut unseated: BTreeSet<String> = BTreeSet::new();
        // The scan's triggers of seated candidates: held (with the release marker) or resting at `E`.
        let mut held: BTreeMap<String, &'static str> = BTreeMap::new();
        let mut rested: BTreeSet<String> = BTreeSet::new();
        // D10: the pre-open read's notes the scan's triggers of seated candidates carry.
        let mut read_notes: BTreeMap<String, Vec<(&'static str, i128)>> = BTreeMap::new();
        let mut markets: Vec<MarketId> = Vec::new();
        for read in reads {
            let market = read.key.market();
            if !markets.contains(&market) {
                markets.push(market);
            }
        }
        for market in markets {
            let calendar = self.composition.boot.calendar(market);
            let in_window = entry_window(calendar, now);
            let watch =
                pre_open_watch(calendar, now).filter(|_| self.resting_policy.pre_open.enabled);
            if !in_window && watch.is_none() {
                continue;
            }
            let date = local_date(market, now);
            let mut pass = RestingPass {
                market: market.code(),
                ..RestingPass::default()
            };
            if !in_window {
                // D10: before the batch the seats are only named (the collector, the extended
                // book); nothing is judged or reported.
                let (ranked, _) = self.resting_rank(market, now, &mut pass);
                let placed = seats(
                    ranked.iter().map(|ranked| ranked.sector.as_str()),
                    &self.resting_policy,
                );
                if let Some(span) = watch {
                    self.pre_open_track(market, span, &ranked, &placed);
                }
                continue;
            }
            // The accounts of the market that take new risk now; a past session's marks leave.
            let accounts: Vec<(String, bool, bool, i64)> = reads
                .iter()
                .filter(|read| read.key.market() == market && read.new_risk.is_ok())
                .map(|read| {
                    (
                        read.key.account_id().to_owned(),
                        read.primary,
                        read.is_shadow(),
                        read.view.cash_available.raw(),
                    )
                })
                .collect();
            self.pass_seen.retain(|(account, _), (day, _)| {
                *day >= date || !accounts.iter().any(|(held, ..)| held == account)
            });
            let seen = &self.pass_seen;
            self.cash_waits.retain(|key, _| seen.contains_key(key));
            let (ranked, graded_out) = self.resting_rank(market, now, &mut pass);
            let mut local: BTreeSet<String> = graded_out
                .into_iter()
                .filter(|id| drafted.contains(id))
                .collect();
            let placed = seats(
                ranked.iter().map(|ranked| ranked.sector.as_str()),
                &self.resting_policy,
            );
            if let Some(span) = watch {
                self.pre_open_track(market, span, &ranked, &placed);
            }
            // D10: the market's own gap, once per market and tick, inside the read's span only.
            let market_gap = self
                .pre_open_due(market, now)
                .then(|| self.pre_open_market_gap(market, now));
            for (ranked, seat) in ranked.iter().zip(placed) {
                let id = ranked.id.as_str().to_owned();
                match seat {
                    Seat::Out => {
                        if drafted.contains(&id) {
                            local.insert(id);
                        }
                        continue;
                    }
                    Seat::Planned => {
                        if drafted.contains(&id) {
                            local.insert(id.clone());
                        }
                        pass.planned.push(id);
                        continue;
                    }
                    Seat::Resting => pass.resting.push(id.clone()),
                }
                // D10: the pre-open read of this candidate (module doc).
                let read = market_gap.map(|gap| self.pre_open_judge(market, ranked, now, gap));
                if let Some(decision) = &read {
                    pass.pre_open.push(decision.clone());
                }
                let below_x = read
                    .as_ref()
                    .filter(|decision| decision.outcome == PreOpenOutcome::BelowX);
                let final_check = read
                    .as_ref()
                    .is_some_and(|decision| decision.phase == PreOpenPhase::GapCheck);
                if drafted.contains(&id) {
                    // 2026-11-03 (039200): the scan's trigger of a seated candidate is this pass's
                    // entry — the pre-open read (D10; the gap check alone with the read off), the
                    // session's price inside it, and its limit at `E`, never its setup's chase cap.
                    let hold = match (&read, below_x) {
                        (_, Some(decision)) => Some((OPEN_GAP_BELOW_X, read_words(decision))),
                        (Some(_), None) => None,
                        (None, None) => self
                            .open_gap_hold(market, ranked, now)
                            .map(|why| (OPEN_GAP_BELOW_X, why)),
                    }
                    .or_else(|| self.session_price_hold(market, ranked, now));
                    match hold {
                        Some((code, why)) => {
                            held.insert(id.clone(), code);
                            pass.skipped.push((id, why));
                        }
                        None => {
                            if let Some(decision) = read.as_ref().filter(|d| d.outcome.judged()) {
                                read_notes.insert(id.clone(), decision.notes());
                            }
                            rested.insert(id);
                        }
                    }
                    continue;
                }
                let waiting = matches!(ranked.entry, Some(EntryState::Watch | EntryState::Armed));
                let mut needs: BTreeSet<String> = BTreeSet::new();
                let mut trigger = false;
                for (account, primary, shadow, cash) in &accounts {
                    let key = (account.clone(), id.clone());
                    if self.pass_seen.get(&key) == Some(&(date, ranked.revision)) {
                        // Refused for cash: drafted again once the free cash grew past it.
                        if !self.cash_waits.get(&key).is_some_and(|was| cash > was) {
                            continue;
                        }
                        self.cash_waits.remove(&key);
                    }
                    if !*shadow && !self.tradable(account, ranked.id.instrument_id()) {
                        continue;
                    }
                    if *primary {
                        // The primary account plans a candidate that waits; one it ordered or
                        // holds at its trigger is its own already.
                        if !waiting {
                            continue;
                        }
                        trigger = true;
                    }
                    needs.insert(account.clone());
                }
                if needs.is_empty() {
                    continue;
                }
                match (&read, below_x) {
                    // D10: at or under `X` from the batch on — for the session at the gap check,
                    // judged again the next tick before it (the KRX call's answer may lift it).
                    (_, Some(decision)) => {
                        if final_check {
                            for account in needs {
                                self.pass_seen
                                    .insert((account, id.clone()), (date, ranked.revision));
                            }
                        }
                        pass.skipped.push((id, read_words(decision)));
                        continue;
                    }
                    (Some(_), None) => {}
                    // FIX-1025 D6 (the read off): a fresh open estimate at or under `X` holds it
                    // for the session.
                    (None, None) => {
                        if let Some(why) = self.open_gap_hold(market, ranked, now) {
                            for account in needs {
                                self.pass_seen
                                    .insert((account, id.clone()), (date, ranked.revision));
                            }
                            pass.skipped.push((id, why));
                            continue;
                        }
                    }
                }
                // 2026-11-03: inside the session, a price of the session over `X` — judged again
                // the next tick (nothing marked seen).
                if let Some((_, why)) = self.session_price_hold(market, ranked, now) {
                    pass.skipped.push((id, why));
                    continue;
                }
                match self.scan.resting_draft(&ranked.id, at, self.seq, trigger) {
                    Ok((mut draft, last)) => {
                        self.seq = last;
                        draft.notes.push((RESTING_DRAFT, 1));
                        if let Some(decision) = read.as_ref().filter(|d| d.outcome.judged()) {
                            draft.notes.extend(decision.notes());
                        }
                        self.pass_accounts
                            .insert(draft.pin.entry_decision_id().to_owned(), needs);
                        placed_drafts.push(draft);
                        pass.drafted += 1;
                    }
                    Err(error) => pass
                        .skipped
                        .push((id, format!("{}: {error}", error.code()))),
                }
            }
            pass.unseated = local.iter().cloned().collect();
            if self.resting_policy.release_unseated {
                unseated.extend(local);
            }
            report.resting.push(pass);
        }
        // The scan's triggers of seated candidates rest at `E` (the planner's `AtLine`), with the
        // pre-open read they were judged on.
        for draft in drafts.iter_mut() {
            if rested.contains(draft.candidate_id.as_str())
                && !draft.notes.iter().any(|(note, _)| *note == RESTING_DRAFT)
            {
                draft.notes.push((RESTING_DRAFT, 1));
            }
            if let Some(notes) = read_notes.remove(draft.candidate_id.as_str()) {
                draft.notes.extend(notes);
            }
        }
        // The scan's triggers without a seat, or held, leave unplanned (module doc, "Which").
        drafts.retain(|draft| {
            !unseated.contains(draft.candidate_id.as_str())
                && !held.contains_key(draft.candidate_id.as_str())
        });
        for (id, code) in &held {
            let Some(candidate) = self
                .scan
                .candidates()
                .iter()
                .find(|record| record.id().as_str() == id.as_str())
                .map(|record| record.id().clone())
            else {
                continue;
            };
            if let Err(error) = self.scan.release_trigger(&candidate, code, at) {
                report.refuse("scan.release_trigger", error.code(), &error);
            }
        }
        for id in &unseated {
            let Some(candidate) = self
                .scan
                .candidates()
                .iter()
                .find(|record| record.id().as_str() == id.as_str())
                .map(|record| record.id().clone())
            else {
                continue;
            };
            if let Err(error) = self.scan.release_trigger(&candidate, RESTING_UNSEATED, at) {
                report.refuse("scan.release_trigger", error.code(), &error);
            }
        }
        let placed = placed_drafts.len();
        drafts.extend(placed_drafts);
        placed
    }

    /// The market's candidates the pass ranks (module doc, "Which"), in the standing order, and
    /// those of a resting playbook its grades leave out.
    fn resting_rank(
        &self,
        market: MarketId,
        now_ns: i64,
        pass: &mut RestingPass,
    ) -> (Vec<Ranked>, BTreeSet<String>) {
        let mut members = Vec::new();
        let mut graded_out = BTreeSet::new();
        for record in self.scan.candidates().iter() {
            let id = record.id();
            if !record.is_open()
                || record.state() != stock_domain::candidate::CandidateState::ScenarioReady
                || !matches!(
                    record.entry(),
                    Some(
                        EntryState::Watch
                            | EntryState::Armed
                            | EntryState::Triggered
                            | EntryState::OrderPending
                    )
                )
                || self.markets.get(id.instrument_id()) != Some(&market)
                || self.scan.is_parked(id.as_str())
            {
                continue;
            }
            let Some(scenario) = record.scenario() else {
                continue;
            };
            let (Some(preview), Some(basis)) = (
                self.list_previews.get(id.as_str()),
                self.rank_basis.get(id.as_str()),
            ) else {
                pass.no_preview += 1;
                pass.no_preview_why
                    .push((id.as_str().to_owned(), self.no_preview_code(id)));
                continue;
            };
            // 2026-10-28: PB-BRK rests on its pre-breakout line only (the V2 factory's
            // `SCENARIO_PRE_BREAKOUT`, `E` a D1 ATR under the pivot). A PB-BRK scenario whose `E` is
            // the pivot (a `SETUP_SCENARIO_FACTORY_V1` version's) is no resting kind — a buy limit
            // at the pivot under the market would buy at once inside the base: the scan's own
            // trigger enters it, as before.
            let playbook = basis.playbook().filter(|playbook| {
                *playbook != stock_strategy::playbook::Playbook::Brk
                    || scenario.coordinates().support().is_some_and(|support| {
                        support.cause == stock_domain::scenario::SupportRevision::PRE_BREAKOUT
                    })
            });
            if !eligible(
                preview.scores.grade.as_deref(),
                playbook,
                &self.resting_policy,
            ) {
                if playbook
                    .and_then(EntryKind::of_playbook)
                    .is_some_and(|kind| kind == EntryKind::Resting)
                {
                    graded_out.insert(id.as_str().to_owned());
                }
                continue;
            }
            // 2026-10-28: a stock graded outside the package's admitted stock grades takes no
            // seat — the planner would refuse its draft (g19c6) and the seat would idle the
            // session; it waits on the list, its grade or cause stated. The grades are the
            // market's, as the planner reads them ([`seat_admits_stock_grade`]).
            let declared = self
                .active
                .members
                .get(id.strategy_id())
                .and_then(|member| {
                    member
                        .verified
                        .compiled
                        .frozen
                        .ir
                        .entry
                        .admitted_stock_grades()
                });
            let graded = basis.stock_grade();
            if let Some(declared) = declared
                && !seat_admits_stock_grade(market, &declared, &graded)
            {
                let stated = match &graded {
                    stock_strategy::playbook::profile::Graded::Grade { grade, basis, .. } => {
                        let (used, all) = basis.items();
                        let missing: Vec<&str> = basis.missing.iter().map(|(id, _)| *id).collect();
                        format!(
                            "{} {used}/{all} missing {}",
                            grade.code(),
                            missing.join(",")
                        )
                    }
                    stock_strategy::playbook::profile::Graded::Ungraded { cause } => {
                        format!("UNGRADED {cause}")
                    }
                };
                pass.stock_graded_out.push((id.as_str().to_owned(), stated));
                graded_out.insert(id.as_str().to_owned());
                continue;
            }
            // DESK-1101 I-4: a candidate the AI selection made `WATCH` or `REJECT` takes no seat
            // either — the planner would refuse its draft (g19c7) and the seat would idle the
            // session while a final candidate waits for one. No verdict = the rule (a seat as
            // before).
            if let Some(admission) = basis.ai_admission()
                && !admission.admits()
            {
                pass.ai_graded_out
                    .push((id.as_str().to_owned(), admission.words()));
                graded_out.insert(id.as_str().to_owned());
                continue;
            }
            // OVERHAUL-1103 O-17 · O-17b: nor one whose earnings event reacts in the window
            // without an AI final view that admits it (a bad expectation, or none) — the planner
            // would refuse its draft (g19c8/g19c9); judged again at the next batch, after the
            // event. Both markets alike.
            if let Some(reading) = self.earnings_reading(market, id.instrument_id(), now_ns) {
                let final_view = basis.ai_final_earnings_view();
                let gate = stock_strategy::playbook::earnings::admission(
                    Some(&reading),
                    final_view.as_ref().map(Option::as_ref),
                );
                if gate.refuses() {
                    pass.earnings_held
                        .push((id.as_str().to_owned(), reading.ahead.words()));
                    graded_out.insert(id.as_str().to_owned());
                    continue;
                }
            }
            // OVERHAUL-1103 O-18: a D3 candidate on a stock the D3 filter hits takes no seat either
            // — the planner would refuse its draft (g19c10) — where its package reads the filter in
            // the market. Its scenario stays on its record; an unknown filter takes a seat.
            let filters = self
                .active
                .members
                .get(id.strategy_id())
                .is_some_and(|member| {
                    member
                        .verified
                        .compiled
                        .frozen
                        .ir
                        .entry
                        .d3_filter_in(market.code())
                });
            if filters && let Some(words) = basis.d3_filter_hit(id.structural_scope()) {
                pass.d3_filtered_out.push((id.as_str().to_owned(), words));
                graded_out.insert(id.as_str().to_owned());
                continue;
            }
            members.push((record, scenario, basis));
        }
        let inputs: Vec<_> = members
            .iter()
            .map(|(record, scenario, basis)| {
                basis.input(record.id().as_str(), scenario.coordinates().entry().scale())
            })
            .collect();
        let order = standing_order(&inputs, super::super::plan::UNCLASSIFIED_SECTOR);
        let mut ranked: Vec<Ranked> = order
            .into_iter()
            .map(|index| {
                let (record, scenario, basis) = &members[index];
                let coordinates = scenario.coordinates();
                let instrument = record.id().instrument_id();
                let close = self
                    .bars
                    .latest_completed(instrument, stock_domain::arrow_schema::Timeframe::D1)
                    .map(|last| last.bar.close());
                Ranked {
                    id: record.id().clone(),
                    sector: basis.sector_key().to_owned(),
                    revision: scenario.revision(),
                    entry: record.entry(),
                    floor: coordinates
                        .structure_floor()
                        .filter(|floor| floor.raw() < coordinates.entry().raw()),
                    near: within_reach(
                        close,
                        coordinates.entry(),
                        self.view_atr.get(instrument).copied(),
                    ),
                    entry_price: coordinates.entry(),
                }
            })
            .collect();
        // Within reach first, each part in the standing order (a stable sort).
        ranked.sort_by_key(|ranked| !ranked.near);
        (ranked, graded_out)
    }

    /// Why `ranked` is not placed now (module doc, FIX-1025 D6): inside the gap-down check's span,
    /// its instrument's open estimate fresh and at or under its `X`; `None` = placed as before (no
    /// span, no `X`, no fresh estimate, another scale).
    fn open_gap_hold(&self, market: MarketId, ranked: &Ranked, now: i64) -> Option<String> {
        if !open_check_due(self.composition.boot.calendar(market), now) {
            return None;
        }
        let estimate = self
            .extended
            .open_estimate(market, ranked.id.instrument_id(), now)
            .ok()?;
        open_gap_below_x(ranked.floor?, &estimate, now)
    }

    /// The session price check (module doc, "When", 2026-11-03): inside the regular session, the
    /// instrument's latest print or minute since the open over the candidate's `X` places it;
    /// none yet, or one at or under `X`, holds it this tick — `(marker, why)`. Outside the
    /// regular session, or without an `X`, nothing is held here (the gap check and the planner
    /// judge those).
    fn session_price_hold(
        &self,
        market: MarketId,
        ranked: &Ranked,
        now: i64,
    ) -> Option<(&'static str, String)> {
        let calendar = self.composition.boot.calendar(market);
        if calendar.session_state(now).ok() != Some(SessionState::Regular) {
            return None;
        }
        let open =
            crate::execution::extended_hours::pre_open_window(calendar, local_date(market, now))
                .map(|window| window.close_ns);
        let instrument = ranked.id.instrument_id();
        let price = match (open, self.composition.view(market, instrument, 0, now)) {
            (Some(open), Ok(view)) => session_price(&view, open),
            _ => None,
        };
        let Some(price) = price else {
            return Some((
                RESTING_SESSION_PRICE_PENDING,
                format!(
                    "{RESTING_SESSION_PRICE_PENDING}: no fresh print or minute of this session yet for {instrument}: not placed this tick"
                ),
            ));
        };
        let floor = ranked.floor?;
        let scale = price.scale().max(floor.scale());
        let below = match (price.normalize_to(scale), floor.normalize_to(scale)) {
            (Ok(price), Ok(floor)) => price.raw() <= floor.raw(),
            // Not comparable on one scale: not placed on a price it cannot read.
            _ => true,
        };
        below.then(|| {
            (
                RESTING_SESSION_BELOW_X,
                format!(
                    "{RESTING_SESSION_BELOW_X}: the session's last price {}e-{} is at or under X {}e-{}: not placed this tick",
                    price.raw(),
                    price.scale(),
                    floor.raw(),
                    floor.scale()
                ),
            )
        })
    }

    /// Marks what `account`'s batch judged of the tick's drafts (module doc, "When"): a pass
    /// draft it planned and the planner decided — granted, refused, held for its truth — is
    /// judged for its session and revision; a refusal for the account's broker truth or its
    /// link's room (`TRUTH_*`, `OUTBOX_BACKPRESSURE`) is judged again next tick, whatever drafted
    /// it.
    pub(super) fn mark_pass_judged(
        &mut self,
        account: &str,
        market: MarketId,
        drafts: &[EntryIntentDraft],
        refusals: &[(String, String)],
        (free_cash, now_ns): (i64, i64),
    ) {
        let date = local_date(market, now_ns);
        let again: BTreeSet<&str> = refusals
            .iter()
            .filter(|(_, condition)| {
                condition.starts_with("TRUTH_") || condition.starts_with("OUTBOX_BACKPRESSURE")
            })
            .map(|(candidate, _)| candidate.as_str())
            .collect();
        for candidate in &again {
            self.pass_seen
                .remove(&(account.to_owned(), (*candidate).to_owned()));
        }
        // 2026-10-28 (lead decision): a draft refused for cash — under half its shares — waits for
        // the free cash to grow past what it was refused on (`CashWaits`).
        for (candidate, condition) in refusals {
            if condition == CASH_SHORT || condition.starts_with(super::super::plan::RANK_RESERVED) {
                self.cash_waits
                    .insert((account.to_owned(), candidate.clone()), free_cash);
            }
        }
        for draft in drafts {
            let candidate = draft.candidate_id.as_str();
            if again.contains(candidate)
                || !self
                    .pass_accounts
                    .get(draft.pin.entry_decision_id())
                    .is_some_and(|accounts| accounts.contains(account))
            {
                continue;
            }
            self.pass_seen.insert(
                (account.to_owned(), candidate.to_owned()),
                (date, draft.scenario.revision()),
            );
        }
    }
}

/// D10: the span before `calendar`'s regular open in which the seated candidates are named to the
/// collector and read by the extended book (module doc; KR from 08:00, the US from 08:00 ET):
/// the session's date and its open, `None` outside it or on a closed day.
fn pre_open_watch(calendar: &dyn MarketCalendar, now: i64) -> Option<(NaiveDate, i64)> {
    let market = calendar.market();
    let date = local_date(market, now);
    let open = crate::execution::extended_hours::pre_open_window(calendar, date)?.close_ns;
    (now >= open.saturating_sub(pre_open::watch_lead_ns(market)) && now < open)
        .then_some((date, open))
}

/// The pass's words for a candidate the pre-open read holds (module doc).
fn read_words(decision: &PreOpenDecision) -> String {
    let p = decision.p.map_or_else(
        || "none".to_owned(),
        |(raw, scale)| format!("{raw}e-{scale}"),
    );
    let x = decision
        .x
        .map_or_else(|| "none".to_owned(), |x| x.to_string());
    format!(
        "{}: the open estimate {p} ({}{}) is at or under X {x}: not placed {}",
        decision.code,
        decision.source.unwrap_or("no source"),
        if decision.carried { ", carried" } else { "" },
        match decision.phase {
            PreOpenPhase::Batch => "now, judged again the next tick",
            PreOpenPhase::GapCheck => "this session",
        }
    )
}

impl Runner {
    /// D10: whether the pre-open read judges `market`'s seated candidates at `now` — on, and
    /// inside the batch's span (KR 08:45, the US 08:25 ET, to the open; the gap check's within).
    fn pre_open_due(&self, market: MarketId, now: i64) -> bool {
        self.resting_policy.pre_open.enabled
            && pre_open_batch(self.composition.boot.calendar(market), now)
    }

    /// D10: names `ranked`'s resting seats (`placed`) for `market`'s session `(date, open)` —
    /// grown over the span, a new session starting afresh (module doc).
    fn pre_open_track(
        &mut self,
        market: MarketId,
        (date, open): (NaiveDate, i64),
        ranked: &[Ranked],
        placed: &[Seat],
    ) {
        if !self.resting_policy.pre_open.enabled {
            return;
        }
        let watched = self
            .pre_open
            .watched
            .entry(market.code())
            .or_insert_with(|| (market, date, open, BTreeSet::new()));
        if watched.1 != date || watched.2 != open {
            *watched = (market, date, open, BTreeSet::new());
            let since = date.pred_opt().unwrap_or(date);
            self.pre_open.last.retain(|_, (day, ..)| *day >= since);
        }
        for (ranked, seat) in ranked.iter().zip(placed) {
            if *seat == Seat::Resting {
                watched.3.insert(ranked.id.instrument_id().to_owned());
            }
        }
    }

    /// D10: the candidates seated before their market's open at `now_ns`, as `hot_demand.v1`
    /// names them to the collector (`pre_open_seats`, module doc).
    pub fn pre_open_seats(&self, now_ns: i64) -> Vec<stock_stream::hot_demand::PreOpenSeat> {
        self.pre_open
            .watched
            .values()
            .filter(|(.., open, _)| now_ns < *open)
            .flat_map(|(market, _, _, ids)| {
                ids.iter().map(|id| stock_stream::hot_demand::PreOpenSeat {
                    market: *market,
                    instrument_id: id.clone(),
                })
            })
            .collect()
    }

    /// D10: the instruments seated before their market's open at `now_ns` — the extended book
    /// reads their pre-open prices beside the lots' (module doc).
    pub(super) fn pre_open_watched(&self, now_ns: i64) -> BTreeSet<String> {
        self.pre_open
            .watched
            .values()
            .filter(|(.., open, _)| now_ns < *open)
            .flat_map(|(.., ids)| ids.iter().cloned())
            .collect()
    }

    /// D10: `ranked`'s pre-open read at `now` (module doc): the verdict on its freshest open
    /// estimate, its gap and the market's (`market_gap`), and an overnight filing; a verdict of
    /// an earlier fresh read of the session and revision is carried while the estimate is stale.
    fn pre_open_judge(
        &mut self,
        market: MarketId,
        ranked: &Ranked,
        now: i64,
        market_gap: (Option<i64>, usize),
    ) -> PreOpenDecision {
        let phase = if open_check_due(self.composition.boot.calendar(market), now) {
            PreOpenPhase::GapCheck
        } else {
            PreOpenPhase::Batch
        };
        let instrument = ranked.id.instrument_id();
        let (prev_close, close_ns) = self.pre_open_prev_close(market, instrument, now);
        let disclosure = close_ns.map(|close_ns| {
            self.polled_of(market, instrument, now)
                .iter()
                .any(|filing| filing.available_at_ns > close_ns && filing.available_at_ns <= now)
        });
        let input = pre_open::PreOpenInput {
            entry: ranked.entry_price,
            floor: ranked.floor,
            estimate: self
                .extended
                .open_estimate(market, instrument, now)
                .map_err(|gap| format!("{gap:?}")),
            now,
            prev_close,
            atr: self.view_atr.get(instrument).copied(),
            market_gap,
            disclosure,
        };
        let decision = pre_open::decide(ranked.id.as_str(), phase, &input);
        let date = local_date(market, now);
        let key = ranked.id.as_str();
        if decision.outcome.judged() {
            self.pre_open
                .last
                .insert(key.to_owned(), (date, ranked.revision, decision.clone()));
            return decision;
        }
        match self.pre_open.last.get(key) {
            Some((day, revision, last)) if *day == date && *revision == ranked.revision => {
                PreOpenDecision {
                    phase,
                    carried: true,
                    no_p: decision.no_p,
                    ..last.clone()
                }
            }
            _ => decision,
        }
    }

    /// D10: `instrument`'s close of the session completed last at `now` (its D1 bar of that
    /// session, none of another) and that session's end.
    fn pre_open_prev_close(
        &self,
        market: MarketId,
        instrument: &str,
        now: i64,
    ) -> (Option<Price>, Option<i64>) {
        let calendar = self.composition.boot.calendar(market);
        let Ok(Some(session)) = calendar.latest_completed_session(now) else {
            return (None, None);
        };
        let end = stock_data::resample::session_interval(
            stock_domain::arrow_schema::Timeframe::D1,
            calendar,
            session,
        )
        .ok()
        .flatten()
        .map(|interval| interval.end_ns);
        let close = self
            .bars
            .latest_completed(instrument, stock_domain::arrow_schema::Timeframe::D1)
            .filter(|last| local_date(market, last.bar.ts_ns()) == session)
            .map(|last| last.bar.close());
        (close, end)
    }

    /// D10: the market's gap at `now` (module doc): the median gap of `market`'s instruments the
    /// extended book reads with a fresh estimate and a close of the session before.
    fn pre_open_market_gap(&self, market: MarketId, now: i64) -> (Option<i64>, usize) {
        let gaps = self
            .extended
            .instruments()
            .iter()
            .filter(|id| self.markets.get(id.as_str()) == Some(&market))
            .filter_map(|id| {
                let estimate = self
                    .extended
                    .open_estimate(market, id, now)
                    .ok()
                    .filter(|estimate| estimate.fresh_at(now, OPEN_ESTIMATE_MAX_AGE_NS))?;
                let close = self.pre_open_prev_close(market, id, now).0?;
                let p = estimate.price.normalize_to(close.scale()).ok()?;
                pre_open::gap_bp(p.raw(), close.raw())
            })
            .collect();
        pre_open::market_gap_bp(gaps)
    }
}

#[cfg(test)]
mod tests {
    use stock_strategy::playbook::Playbook;

    use super::*;

    /// 11-02: the seat admits the market's grades, as the planner does — a KR B-graded stock under
    /// a package declaring S·A takes a seat (정민님 2026-11-01 "국장만 S·A·B"), a US one does not, a
    /// C or an ungraded stock nowhere. The seat read the package's S·A alone before: no KR B
    /// candidate rested a limit while the planner admitted it.
    #[test]
    fn a_kr_b_graded_stock_takes_a_seat_as_the_planner_admits_it() {
        use stock_strategy::playbook::profile::{GradeBasis, Graded, StockGrade};
        let sa = [StockGrade::S, StockGrade::A];
        let graded = |grade| Graded::Grade {
            grade,
            story_ppm: 500_000,
            basis: GradeBasis::default(),
        };
        assert!(seat_admits_stock_grade(
            MarketId::Kr,
            &sa,
            &graded(StockGrade::B)
        ));
        assert!(seat_admits_stock_grade(
            MarketId::Kr,
            &sa,
            &graded(StockGrade::A)
        ));
        assert!(!seat_admits_stock_grade(
            MarketId::Us,
            &sa,
            &graded(StockGrade::B)
        ));
        assert!(!seat_admits_stock_grade(
            MarketId::Kr,
            &sa,
            &graded(StockGrade::C)
        ));
        let ungraded = Graded::Ungraded {
            cause: "STORY_NOT_SUPPLIED".to_owned(),
        };
        assert!(!seat_admits_stock_grade(MarketId::Kr, &sa, &ungraded));
    }

    /// 정민님 2026-11-03: an `E` within 1.5 ATR of the latest close is within reach (a seat first);
    /// farther, or with no close or no ATR, it is not.
    #[test]
    fn an_entry_within_one_and_a_half_atr_is_within_reach() {
        let p = |raw| Price::new(raw, 0).expect("price");
        assert!(
            within_reach(Some(p(10_000)), p(9_700), Some(200.0)),
            "1.5 ATR under"
        );
        assert!(
            !within_reach(Some(p(10_000)), p(9_690), Some(200.0)),
            "1.55 ATR"
        );
        assert!(
            within_reach(Some(p(10_000)), p(10_100), Some(200.0)),
            "above the close"
        );
        assert!(!within_reach(None, p(9_900), Some(200.0)), "no close");
        assert!(!within_reach(Some(p(10_000)), p(9_900), None), "no ATR");
    }

    /// 2026-10-28 (정민님 17:2x): the US batch window opens 65 minutes before the regular open (the
    /// NYSE calendar's 09:30 ET — 21:25 KST on 2026-10-28, daylight saving), not at the pre-market's
    /// 04:00 ET; the regular session takes entries as before, and a minute before its close none.
    #[test]
    fn the_us_batch_window_opens_an_hour_before_the_open() {
        use chrono::TimeZone;
        let nyse = stock_data::calendar::UsRuleCalendar::nyse("resting-window").expect("NYSE");
        let et = |h: u32, m: u32| {
            stock_data::calendar::session::market_tz(MarketId::Us)
                .with_ymd_and_hms(2026, 10, 28, h, m, 0)
                .single()
                .expect("an ET instant")
                .timestamp_nanos_opt()
                .expect("ns")
        };
        assert!(
            !entry_window(&nyse, et(4, 30)),
            "the pre-market's start: no batch yet"
        );
        assert!(
            !entry_window(&nyse, et(8, 24)),
            "the evening's story run and fill: not yet"
        );
        assert!(
            entry_window(&nyse, et(8, 25)),
            "65 minutes before the open: the batch"
        );
        assert!(entry_window(&nyse, et(9, 15)));
        assert!(entry_window(&nyse, et(10, 0)), "the regular session");
        assert!(
            !entry_window(&nyse, et(15, 59)),
            "a minute before the close"
        );
        assert!(
            !pre_open_batch(&nyse, et(8, 0)),
            "the planner's gate reads the same"
        );
        assert!(pre_open_batch(&nyse, et(9, 0)));
    }

    /// OVERHAUL-1103 O-6: the KR batch opens 15 minutes before the 09:00 open — after the 08:15 D1,
    /// the main scan and the 08:33 AI selection — not at the opening call's 08:30 start; the
    /// regular session takes entries as before.
    #[test]
    fn the_kr_batch_window_opens_after_the_morning_board() {
        use chrono::TimeZone;
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 3).expect("a date");
        let krx = stock_data::calendar::TradingDaySet::kr(
            std::collections::BTreeSet::from([day]),
            (day, day),
            "resting-window-kr",
        )
        .expect("KRX");
        let kst = |h: u32, m: u32| {
            stock_data::calendar::session::market_tz(MarketId::Kr)
                .with_ymd_and_hms(2026, 11, 3, h, m, 0)
                .single()
                .expect("a KST instant")
                .timestamp_nanos_opt()
                .expect("ns")
        };
        assert!(
            !entry_window(&krx, kst(8, 30)),
            "the opening call's start: the board is in, the AI is not"
        );
        assert!(!entry_window(&krx, kst(8, 44)), "the AI's deadline");
        assert!(
            entry_window(&krx, kst(8, 45)),
            "15 minutes before the open: the batch"
        );
        assert!(entry_window(&krx, kst(9, 30)), "the regular session");
        assert!(
            !pre_open_batch(&krx, kst(8, 40)),
            "the planner's gate reads the same"
        );
        assert!(pre_open_batch(&krx, kst(8, 50)));
    }

    /// 정민님 2026-10-21 (A3 "섹터 상한"): seven A/B names of one sector, ranked → the best five
    /// keep a scenario and the best three of them rest a limit; another sector and the
    /// unclassified bucket each count their own seats under the same caps.
    #[test]
    fn seven_names_of_one_sector_plan_five_and_rest_three() {
        let policy = RestingPolicy::default();
        let sectors = [
            "SEMIS",
            "SEMIS",
            "BANKS",
            "SEMIS",
            "SEMIS",
            "UNCLASSIFIED",
            "SEMIS",
            "SEMIS",
            "SEMIS",
        ];
        let placed = seats(sectors, &policy);
        let of = |sector: &str| -> Vec<Seat> {
            sectors
                .iter()
                .zip(&placed)
                .filter(|(held, _)| **held == sector)
                .map(|(_, seat)| *seat)
                .collect()
        };
        assert_eq!(
            of("SEMIS"),
            [
                Seat::Resting,
                Seat::Resting,
                Seat::Resting,
                Seat::Planned,
                Seat::Planned,
                Seat::Out,
                Seat::Out
            ]
        );
        assert_eq!(of("BANKS"), [Seat::Resting]);
        assert_eq!(of("UNCLASSIFIED"), [Seat::Resting]);
        let wider = RestingPolicy::new(["A".to_owned()], 2, 1).unwrap();
        assert_eq!(
            seats(["SEMIS", "SEMIS", "SEMIS"], &wider),
            [Seat::Resting, Seat::Planned, Seat::Out]
        );
    }

    /// The lead's A/B rule (2026-10-21): the same resting scenario graded C or D places no order,
    /// graded A or B one; the grades are the policy's, one setting to widen. A playbook that does
    /// not rest (an event, momentum) is never the pass's; PB-BRK rests (2026-10-28: its `E` the
    /// pre-breakout line — the pass keeps a PB-BRK scenario with `E` at the pivot out before this).
    #[test]
    fn only_a_and_b_rest_by_default_and_the_policy_widens_it() {
        let policy = RestingPolicy::default();
        for (grade, placed) in [("A", true), ("B", true), ("C", false), ("D", false)] {
            assert_eq!(
                eligible(Some(grade), Some(Playbook::Pull), &policy),
                placed,
                "{grade}"
            );
        }
        assert!(!eligible(None, Some(Playbook::Pull), &policy), "no grade");
        for playbook in [
            Playbook::Pull,
            Playbook::Rev,
            Playbook::Ret,
            Playbook::BrkPb,
            Playbook::Brk,
        ] {
            assert!(eligible(Some("B"), Some(playbook), &policy), "{playbook:?}");
        }
        for playbook in [Playbook::Evt, Playbook::Mom] {
            assert!(
                !eligible(Some("A"), Some(playbook), &policy),
                "{playbook:?}"
            );
        }
        let wider = RestingPolicy::new(["A", "B", "C"].map(str::to_owned), 5, 3).unwrap();
        assert!(eligible(Some("C"), Some(Playbook::Pull), &wider));
        assert!(RestingPolicy::new(Vec::new(), 5, 3).is_err());
        assert!(RestingPolicy::new(["E".to_owned()], 5, 3).is_err());
        assert!(RestingPolicy::new(["A".to_owned()], 3, 5).is_err());
    }

    /// Every weekday of 2026-09 a trading day of `market`.
    fn weekdays(market: MarketId) -> stock_data::calendar::TradingDaySet {
        use chrono::Datelike;
        let start = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
        stock_data::calendar::TradingDaySet::new(
            market,
            start
                .iter_days()
                .take_while(|day| *day <= end)
                .filter(|day| day.weekday().number_from_monday() <= 5)
                .collect(),
            Default::default(),
            Default::default(),
            (start, end),
            "resting-fixture-v1",
        )
        .unwrap()
    }

    /// 2026-09-22 (a Tuesday) at `h:m:s` at UTC offset `hours`.
    fn at(hours: i32, h: u32, m: u32, s: u32) -> i64 {
        use chrono::TimeZone;
        chrono::FixedOffset::east_opt(hours * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 9, 22, h, m, s)
            .single()
            .unwrap()
            .timestamp_nanos_opt()
            .unwrap()
    }

    /// FIX-1025 D6 (§2 D9): the gap-down check's span is the five minutes before the regular open
    /// — KR 08:55-09:00, the US 09:25-09:30 ET — and an entry not placed yet is held when the open
    /// estimate is fresh and at or under `X` (at `X` too); over `X`, stale, not knowable yet or on
    /// another scale it is placed as before.
    #[test]
    fn a_fresh_open_estimate_at_or_under_x_holds_an_unplaced_entry_before_the_open() {
        let kr = weekdays(MarketId::Kr);
        for (h, m, s, due) in [
            (8, 50, 0, false),
            (8, 54, 59, false),
            (8, 55, 1, true),
            (8, 59, 59, true),
            (9, 0, 1, false),
            (10, 0, 0, false),
        ] {
            assert_eq!(open_check_due(&kr, at(9, h, m, s)), due, "KR {h}:{m}:{s}");
        }
        let us = weekdays(MarketId::Us);
        for (h, m, s, due) in [
            (9, 24, 59, false),
            (9, 25, 1, true),
            (9, 29, 59, true),
            (9, 30, 1, false),
        ] {
            assert_eq!(open_check_due(&us, at(-4, h, m, s)), due, "US {h}:{m}:{s}");
        }

        let now = at(9, 8, 57, 0);
        let estimate = |raw: i64, age_ns: i64| OpenEstimate {
            price: Price::new(raw, 0).unwrap(),
            volume: Some(1_000),
            as_of_ns: now - age_ns,
            received_ns: now - age_ns,
            source: stock_features::OpenEstimateSource::KrxExpected,
        };
        let x = Price::new(9_800, 0).unwrap();
        let held = open_gap_below_x(x, &estimate(9_790, 1_000_000_000), now).expect("held");
        assert!(
            held.starts_with("LADDER_ENTRY_OPEN_GAP_BELOW_X: "),
            "{held}"
        );
        assert!(
            open_gap_below_x(x, &estimate(9_800, 0), now).is_some(),
            "at X"
        );
        assert!(
            open_gap_below_x(x, &estimate(9_810, 0), now).is_none(),
            "over X"
        );
        assert!(
            open_gap_below_x(x, &estimate(9_700, OPEN_ESTIMATE_MAX_AGE_NS + 1), now).is_none(),
            "stale"
        );
        let unknowable = OpenEstimate {
            received_ns: now + 1,
            ..estimate(9_700, 0)
        };
        assert!(
            open_gap_below_x(x, &unknowable, now).is_none(),
            "not knowable yet"
        );
        let scaled = OpenEstimate {
            price: Price::new(97_000, 1).unwrap(),
            ..estimate(9_700, 0)
        };
        assert!(open_gap_below_x(x, &scaled, now).is_none(), "another scale");
    }
}
