//! The lanes and facts the families read.
//!
//! Filled by whoever owns the lanes: until the bar store moves into this crate (the feature-layer
//! design §11 1-b, after de's S6), the host fills them from its bar store and truth view for the
//! instruments of a tick's subjects; then the layer keeps them itself. The kernels read these
//! slices either way.
//!
//! What a source holds is as the system knows it: a lane's bars completed, available and at the
//! instrument's price scale (the host's `readable_bars`), a session's activity of the session of
//! the supply's instant (the host's session check, until the calendars move here with the lanes),
//! the account's broker reconciliation rows, the quotes, the VI answers, the designation fields,
//! the extended sessions' minutes and the open estimates before the open as the runner's readers
//! answer them (their types here, the host maps).
//! The supply reads a lane only up to its instant ([`crate::AsOf`]): a bar ending after it is not
//! read.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::NaiveDate;
use stock_data::bar::Bar;
use stock_data::calendar::MarketCalendar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{Feed, Input};
use stock_strategy::disclosure::PolledFiling;

use crate::score_inputs::{Missing, SectorMember};

/// A completed bar and its end, UTC ns.
pub type HeldBar = (Bar, i64);

/// `map`'s entry of `key` alone.
fn one<V: Clone>(
    map: &HashMap<(MarketId, String), V>,
    key: &(MarketId, String),
) -> HashMap<(MarketId, String), V> {
    map.get(key)
        .map(|value| HashMap::from([(key.clone(), value.clone())]))
        .unwrap_or_default()
}

/// One instrument's activity in the session of the supply's instant (`SESSION.ACTIVITY`): its
/// totals and its RVOL, at the worse of the fact's and its capability's quality.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SessionActivity {
    /// The worse of the fact's and its capability's quality.
    pub quality: Quality,
    /// The session's turnover so far (`session_turnover`).
    pub turnover: Option<Fixed>,
    /// The session's volume so far (`session_volume`).
    pub volume: Option<Fixed>,
    /// The session's RVOL (`tick_rvol`).
    pub tick_rvol: Option<Fixed>,
    /// When the fact's values were observed (its `occurred_at_ns`), UTC ns.
    pub observed_ns: i64,
}

/// One broker reconciliation row of the supply's account × an instrument (the runner's
/// `BrokerTruthStamp`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TruthStamp {
    /// The row's state (`MATCHED`, `DIVERGED_UNKNOWN`, `RECOVERING`).
    pub state: String,
    /// When the reconciliation observed it, UTC ns.
    pub observed_ns: i64,
    /// Until when it holds, UTC ns.
    pub valid_until_ns: i64,
}

/// The instrument's quote as the runner's quote source answers it (`PreflightQuote`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteObservation {
    /// Its quality.
    pub quality: Quality,
    /// The instant it is as of, UTC ns.
    pub as_of_ns: i64,
}

/// What one VI answer says (the collector's `ViObserved`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViObserved {
    /// A VI is on.
    Active,
    /// No VI.
    Clear,
    /// The answer carried neither VI code.
    Unreadable,
}

/// One VI answer (the collector's `ViRow`, the fields the state reads).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViObservation {
    /// The answer's receipt, UTC ns.
    pub ts_ns: i64,
    /// When it became knowable, UTC ns.
    pub available_ns: i64,
    /// Its correction count.
    pub revision: u32,
    /// What it says.
    pub observed: ViObserved,
}

/// What the runner reads of a KR instrument's VI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViSource {
    /// The day's answers.
    Rows(Vec<ViObservation>),
    /// The runner reads no VI source.
    NoSource,
    /// The partition could not be read.
    LakeUnreadable,
}

/// What the runner reads of a KR instrument's exchange designation (the `kr_status` features).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DesignationSource {
    /// The five fields admitted for the session, in `stock_data::kr_status::REQUIRED_FIELDS`
    /// order.
    Fields([Option<f64>; 5]),
    /// No features lake, or no master id for the instrument.
    NoSource,
    /// No answer since the session began.
    NoObservation,
}

/// A runtime fact as the runner's truth view holds it (`NormalizedFact`'s named fields) with its
/// capability's quality, the gate its readers apply (`STRUCTURE.BREAKOUT`, `STRUCTURE.SETUPS` …).
#[derive(Clone, Debug, PartialEq)]
pub struct FactSnapshot {
    /// The view's quality of the fact's capability.
    pub capability_quality: Quality,
    /// The fact's event instant, UTC ns.
    pub occurred_ns: i64,
    /// When it became available, UTC ns.
    pub available_ns: i64,
    /// Its named fixed-point fields.
    pub values: BTreeMap<String, Fixed>,
    /// Its named categorical fields.
    pub codes: BTreeMap<String, String>,
    /// Its named boolean fields.
    pub flags: BTreeMap<String, bool>,
}

/// An instrument's disclosure inputs (the A11 gate's, the §7-1 ⑤ exit's and the §7-1c freeze's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisclosureSource {
    /// The date feed.
    pub feed: DisclosureFeed,
    /// The filings a poll saw (KR `dart_list_poll`, the US 8-K events), each usable from its first
    /// sight.
    pub polled: Vec<PolledFiling>,
}

/// An instrument's dated disclosure list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisclosureFeed {
    /// KR: the `acc_inputs.v1` snapshot admissible at the instant (`AccInputBook::admissible`),
    /// its list of the instrument.
    Snapshot {
        /// The snapshot's id.
        id: String,
        /// Its `disclosures` input of the instrument.
        feed: Input<Feed<Disclosure>>,
    },
    /// KR: no snapshot is admissible (why).
    NoSnapshot(String),
    /// The US: the filer's SEC fetch receipts — the layer reads the 8-K list's coverage from them.
    SecReceipts(Vec<SecReceipt>),
}

/// One SEC fetch of a filer's submissions (`runner_inputs::SecReceipt`, the fields the coverage
/// reads).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SecReceipt {
    /// The window start the read asked for (US date).
    pub since: NaiveDate,
    /// Older filings sit in pages the read did not open.
    pub truncated: bool,
    /// The oldest acceptance in `filings.recent`; `None` = the list was empty.
    pub recent_from_ns: Option<i64>,
    /// When the response was received, UTC ns.
    pub fetched_at_ns: i64,
    /// Our commit of it: usable from then on, UTC ns.
    pub knowable_ns: i64,
}

/// One DART day-list read (the host's `runner_inputs::ListReceipt`): the KST day whose list it
/// read whole through its fetch — what states a KR decision day's filing list read
/// (`disclosure_readings`, "Catalyst coverage").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListReceipt {
    /// Immutable identity.
    pub receipt_id: String,
    /// The KST day whose list was read.
    pub list_date: NaiveDate,
    /// The first page's response: the read covers the list through it.
    pub fetched_at_ns: i64,
    /// Our commit of it: usable from then on.
    pub knowable_ns: i64,
}

/// One extended-session minute (the host's `bars_rest_ext` / `bars_nxt` rows, the fields the low
/// and the US open estimate read).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedMinute {
    /// The minute's start, UTC ns.
    pub ts_ns: i64,
    /// Its low.
    pub low: Price,
    /// Its close (the US pre-market's last one is the open estimate, [`OpenEstimateSource`]).
    pub close: Price,
    /// Its volume.
    pub volume: i64,
    /// When this process received it (its ingestion, else its generation's commit), UTC ns.
    pub received_ns: i64,
    /// Its correction count.
    pub revision: u32,
}

/// The minutes of an extended session starting at `start_ns` knowable at `as_of`, by start: each
/// started at or after the session's start, ended (`ts + 60 s <= as_of`) and received by then, per
/// minute its highest revision (a later one of equal revision wins). The one selection the
/// session's low (`ext_low_session`) and the US open estimate ([`OpenEstimateSource::UsPreMinute`])
/// read.
#[must_use]
pub fn knowable_minutes(
    start_ns: i64,
    minutes: &[ExtendedMinute],
    as_of: i64,
) -> BTreeMap<i64, ExtendedMinute> {
    const MINUTE_NS: i64 = 60_000_000_000;
    let mut latest: BTreeMap<i64, ExtendedMinute> = BTreeMap::new();
    for minute in minutes.iter().filter(|m| {
        m.ts_ns >= start_ns && m.ts_ns.saturating_add(MINUTE_NS) <= as_of && m.received_ns <= as_of
    }) {
        let held = latest.entry(minute.ts_ns).or_insert(*minute);
        if minute.revision >= held.revision {
            *held = *minute;
        }
    }
    latest
}

/// What the runner reads of an instrument's extended session.
#[derive(Clone, Debug, PartialEq)]
pub enum ExtendedTape {
    /// The session's start and its minutes.
    Minutes {
        /// The session's start, UTC ns.
        start_ns: i64,
        /// Its minutes, any order.
        minutes: Vec<ExtendedMinute>,
    },
    /// The session's tape is not collected (`NXT_NOT_COLLECTED`).
    NotCollected,
    /// The last read of the tape failed (`EXT_TAPE_NOT_READ`).
    Unreadable,
}

/// Where an instrument's open estimate comes from (FIX-1025 D5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenEstimateSource {
    /// KR: the KRX opening call's expected price (`antc_cnpr`, the collector's `open_auction`).
    KrxExpected,
    /// The US: the close of the pre-market's last complete traded minute (`bars_rest_ext`,
    /// `US_PRE`).
    UsPreMinute,
    /// KR before the KRX call answers (OVERHAUL-1103 D10, 08:00–08:50): the close of NXT's
    /// pre-market last complete traded minute (`bars_nxt`, `NXT_PRE`), once the session traded
    /// enough minutes and shares to count (the runner's floor). Another venue's thin trading: the
    /// KRX call's answer replaces it as soon as there is one.
    NxtPreMinute,
}

impl OpenEstimateSource {
    /// Contract string (`KRX_EXPECTED`, `US_PRE_MINUTE`, `NXT_PRE_MINUTE`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            OpenEstimateSource::KrxExpected => "KRX_EXPECTED",
            OpenEstimateSource::UsPreMinute => "US_PRE_MINUTE",
            OpenEstimateSource::NxtPreMinute => "NXT_PRE_MINUTE",
        }
    }
}

/// An instrument's estimate of its regular open, read before the open (FIX-1025 D5): the price the
/// gap-down check of a resting entry compares with its scenario's `X` (D9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenEstimate {
    /// The estimate, at the instrument's price scale.
    pub price: Price,
    /// The volume beside it (KR the call's expected volume `antc_vol`, the US the minute's);
    /// `None` when not stated.
    pub volume: Option<i64>,
    /// The instant the price is the market's as of, UTC ns — the freshness clock: KR the answer's
    /// receipt (the call's running price when asked), the US the minute's end.
    pub as_of_ns: i64,
    /// When this process received it, UTC ns: not knowable before.
    pub received_ns: i64,
    /// Where it comes from.
    pub source: OpenEstimateSource,
}

impl OpenEstimate {
    /// Its age at `at_ns` (`at - as_of`), once knowable (`received <= at`); `None` before.
    #[must_use]
    pub fn age_ns(&self, at_ns: i64) -> Option<i64> {
        (self.received_ns <= at_ns).then(|| at_ns.saturating_sub(self.as_of_ns))
    }

    /// Knowable at `at_ns` and at most `max_age_ns` old then.
    #[must_use]
    pub fn fresh_at(&self, at_ns: i64, max_age_ns: i64) -> bool {
        self.age_ns(at_ns)
            .is_some_and(|age| (0..=max_age_ns).contains(&age))
    }
}

/// Why an instrument has no open estimate (FIX-1025 D5): an estimate the source did not state is
/// this, never a price of zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenEstimateGap {
    /// KR: the newest knowable answer stated `0` — no price formed in the call.
    Zero {
        /// That answer's receipt, UTC ns.
        received_ns: i64,
    },
    /// KR: the newest knowable answer carried no `antc_cnpr` (or no `output2`).
    Absent {
        /// That answer's receipt, UTC ns.
        received_ns: i64,
    },
    /// KR: the newest knowable answer's `antc_cnpr` is not a price.
    NotNumeric {
        /// That answer's receipt, UTC ns.
        received_ns: i64,
    },
    /// Nothing knowable yet: KR no answer of the session, the US no pre-market minute with volume
    /// (or no pre-market open at the instant).
    NotObserved,
    /// KR before the opening call answers: NXT's pre-market traded, but under the deploy's floor
    /// (`runner.pre_open.nxt_floor` — a thin print is no estimate). Its traded minutes and shares
    /// knowable then — told apart from [`OpenEstimateGap::NotObserved`] (O-29 11-04: 24 of 39
    /// seated names read "NotObserved" at the 08:45 batch, 7 of them had NXT minutes).
    BelowFloor {
        /// Traded minutes of the session knowable then.
        minutes: u32,
        /// Their shares.
        volume: i64,
    },
    /// The source could not be read: the reader's words.
    Unreadable(String),
}

/// Why a market's ranking lists know nothing (the host's `ranks::RankUnknown`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankUnknown {
    /// The runner reads no ranking source.
    NoSource,
    /// No row today.
    NoObservation,
    /// Every list's newest answer is too old.
    Stale,
    /// The partition could not be read.
    LakeUnreadable,
}

/// What a market's ranking lists can say (the host's `ranks::RankBookState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankState {
    /// The market has no lists.
    NotApplicable,
    /// Nothing is known, and why.
    Unknown(RankUnknown),
    /// At least one fresh snapshot.
    Ready,
}

/// One line that listed a member, as the score reads it (the host's `ranks::RankListing`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankLine {
    /// A change-rate list's line (KR `FLUCT`, US `US_UP`): the one `intraday_rank` reads.
    pub change_list: bool,
    /// The line's position, 1 = first.
    pub rank: u32,
    /// The answer's change rate (`prdy_ctrt`), verbatim.
    pub change_rate: Option<String>,
}

/// A market's ranking lists as known at the supply's instant (the host's `ranks::RankBook`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankView {
    /// What the lists can say.
    pub state: RankState,
    /// The newest snapshot's receipt read, when any.
    pub snapshot_ns: Option<i64>,
    /// Members: instrument → the lines that list it, in `(list, board)` order.
    pub listings: BTreeMap<String, Vec<RankLine>>,
}

impl RankView {
    /// Lists that list nobody, in `state`.
    pub fn empty(state: RankState) -> RankView {
        RankView {
            state,
            snapshot_ns: None,
            listings: BTreeMap::new(),
        }
    }
}

/// The ladder levels a book row states (the host's `quotes::LADDER_LEVELS`).
pub const LADDER_LEVELS: usize = 10;

/// The depth of an instrument's newest book (SB-64 `BOOK.DEPTH`; the host's `quotes::BookDepth`,
/// field for field): plain data at the market's price scale; a value the book does not state is
/// `None` and `cause` says why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookDepth {
    /// Σ the first five bid sizes (`bid_sum5`).
    pub bid_sum5: Option<i64>,
    /// Σ the first five ask sizes (`ask_sum5`).
    pub ask_sum5: Option<i64>,
    /// Σ the first ten bid sizes (`bid_sum10`).
    pub bid_sum10: Option<i64>,
    /// Σ the first ten ask sizes (`ask_sum10`).
    pub ask_sum10: Option<i64>,
    /// `(bid_sum5 − ask_sum5) / (bid_sum5 + ask_sum5)` at scale 6.
    pub imbalance5: Option<Fixed>,
    /// The same over ten levels.
    pub imbalance10: Option<Fixed>,
    /// Best ask − best bid in ticks of the bid's tick.
    pub spread_ticks: Option<i64>,
    /// The ladder's bids, best first (`bid_px<k>`/`bid_qty<k>`).
    pub bids: [Option<(Fixed, i64)>; LADDER_LEVELS],
    /// The ladder's asks, best first (`ask_px<k>`/`ask_qty<k>`).
    pub asks: [Option<(Fixed, i64)>; LADDER_LEVELS],
    /// The freshness clock; `book_age_ms` = the decision instant − this.
    pub as_of_ns: i64,
    /// The book's own event time.
    pub event_at_ns: i64,
    /// Why a value is missing (`BOOK_NO_LADDER`, `BOOK_NOT_TWO_SIDED`).
    pub cause: Option<&'static str>,
}

/// An instrument's trade flow of the session as knowable at an instant (SB-64 `SESSION.FLOW`;
/// the host's `quotes::SessionFlow`, field for field); `None` keys are values the rows do not
/// state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionFlow {
    /// The newest 체결강도 (scale 2).
    pub cttr_last: Option<Fixed>,
    /// The mean 체결강도 of the last completed minute (scale 2, half to even).
    pub cttr_m1_mean: Option<Fixed>,
    /// Buy-initiated volume of the last completed minute.
    pub buy_vol_m1: i64,
    /// Sell-initiated volume of the last completed minute.
    pub sell_vol_m1: i64,
    /// Buy / (buy + sell) volume of the session so far (scale 6); `None` without a sided print.
    pub buy_ratio_session: Option<Fixed>,
    /// The newest row's receipt (the reading's age clock).
    pub as_of_ns: i64,
    /// How the rows read the side (`CCLD_DVSN`, `BIVL_ASVL_DELTA`).
    pub side_source: &'static str,
}

/// One minute of an instrument's trade flow (SB-64 `trade_flow.v1`, the per-second rows of the
/// minute summed, each second's highest revision knowable at the reading's instant).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlowMinute {
    /// The minute's start, UTC ns.
    pub start_ns: i64,
    /// Buy-initiated volume.
    pub buy: i64,
    /// Sell-initiated volume.
    pub sell: i64,
    /// Volume without a side.
    pub other: i64,
    /// A row of the minute read its side otherwise than by the print's own aggressor code
    /// (`CCLD_DVSN`) — the US cumulative-step approximation (G2 safety audit 2 LOW 9: a minute
    /// that mixes them is not measured).
    pub approximate: bool,
}

/// An instrument's trade flow of the session by minute (FLOW-1018 §1-7 '구현 10-18 — 프로필': a
/// strong band's CVD confirmation reads the judged bar's minutes), oldest first, with how the rows
/// read the side (`CCLD_DVSN` — the print's own aggressor code — or `BIVL_ASVL_DELTA`, the US
/// cumulative-step approximation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinuteFlow {
    /// The minutes with a print.
    pub minutes: Vec<FlowMinute>,
    /// The newest row's side source.
    pub side_source: &'static str,
}

impl MinuteFlow {
    /// The buy- and sell-initiated volume of the minutes starting in `[start_ns, end_ns)`.
    #[must_use]
    pub fn window(&self, start_ns: i64, end_ns: i64) -> (i64, i64) {
        self.minutes
            .iter()
            .filter(|minute| minute.start_ns >= start_ns && minute.start_ns < end_ns)
            .fold((0_i64, 0_i64), |(buy, sell), minute| {
                (
                    buy.saturating_add(minute.buy),
                    sell.saturating_add(minute.sell),
                )
            })
    }

    /// The minutes starting in `[start_ns, end_ns)` whose every row read its side by the print's
    /// own aggressor code, and those with a row that did not ([`FlowMinute::approximate`]).
    #[must_use]
    pub fn window_sides(&self, start_ns: i64, end_ns: i64) -> (usize, usize) {
        self.minutes
            .iter()
            .filter(|minute| minute.start_ns >= start_ns && minute.start_ns < end_ns)
            .fold((0, 0), |(measured, approximate), minute| {
                if minute.approximate {
                    (measured, approximate + 1)
                } else {
                    (measured + 1, approximate)
                }
            })
    }
}

/// The past sessions' cumulative regular volume profiles of an instrument for one session
/// (FLOW-1018 §1-7 '프로필', G2 strategy audit M4: a strong band's time-of-day volume
/// confirmation): the session, its regular open, and the host derivation's answer — each past
/// session's regular volume cumulated through each 30-minute step from its open, on the session's
/// share count (the host's `regular_sessions::RegularDay::profile`) — or why there is none
/// (`<code>:<why>`, `TOD_PROFILES_NOT_SET`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodProfiles {
    /// The session (its market-local date).
    pub session: NaiveDate,
    /// Its regular open, UTC ns: the offsets the profiles are at count from it.
    pub open_ns: i64,
    /// The profiles, or why none.
    pub profiles: Result<Vec<Vec<i64>>, String>,
}

/// An instrument's book and flow as its readers answered them: `Err` = the reader's error (its
/// text — the reading's code is the layer's), `Ok(None)` = no row by then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookFlow {
    /// The newest book.
    pub book: Result<Option<BookDepth>, String>,
    /// The session's flow.
    pub flow: Result<Option<SessionFlow>, String>,
}

/// A KR feature row's answer (the host's `LakeInputs::kr_feature`): the newest knowable value and
/// its row's `ts`, or the reader's cause code and words.
pub type FeatureAnswer = Result<(f64, i64), (&'static str, String)>;

/// The flows window's answer for an instrument (the host's `kr_flow::KrFlowBook`, as the rows read
/// it — [`crate::kr_flow`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvestorFlow {
    /// No canonical lake named.
    NoLake,
    /// The window could not be read: the reader's words.
    Unreadable(String),
    /// The window was not read yet.
    NotRead,
    /// None of the window's sessions is covered by a knowable acquisition.
    NotPublished {
        /// The window's sessions, ascending.
        sessions: Vec<NaiveDate>,
    },
    /// The newest covered session and the instrument's cell of it.
    Session {
        /// The session.
        session: NaiveDate,
        /// The instrument's cell.
        cell: InvestorCell,
    },
}

/// An instrument's cell of a covered session (`stock_lake::investor_flows::FlowCell`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvestorCell {
    /// The session is covered and has no row of it: it did not trade.
    NoTrade,
    /// No row of it knowable (not asked, or not yet).
    Unknown,
    /// Its row's net KRW of the three groups the rows read (`None` = the group states none).
    Flow {
        /// `foreign`'s net value.
        foreign: Option<i64>,
        /// `institution`'s net value.
        institution: Option<i64>,
        /// `individual`'s net value.
        individual: Option<i64>,
    },
}

/// One trade date's margin loan balance of one revision (the host's `kr_flow::MarginPoint`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarginPoint {
    /// The trade date.
    pub deal_date: NaiveDate,
    /// The revision.
    pub revision: u32,
    /// When it was received (knowable from then).
    pub available_ns: i64,
    /// Outstanding shares; `None` = the source left it blank.
    pub balance_qty: Option<i64>,
}

/// The margin balances' answer for an instrument (the host's `kr_flow::KrFlowBook`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarginBalances {
    /// No canonical lake named.
    NoLake,
    /// They could not be read: the reader's words.
    Unreadable(String),
    /// They were not read yet.
    NotRead,
    /// What was read: the sessions they were read for ([`crate::kr_flow::FLOW_READ_SESSIONS`])
    /// and every revision of the instrument's trade dates, each with its receipt.
    Read {
        /// The sessions, ascending.
        sessions: Vec<NaiveDate>,
        /// The instrument's points.
        points: Vec<MarginPoint>,
    },
}

/// The time-of-day baseline the host's regular-session book answered for an instrument
/// ([`crate::regular_sessions::RegularSessionBook::tod_baseline_on`] as it answers it, de
/// 2026-10-15): the session, the cutoff and the offset it was asked at — `rvol_tod` reads it only
/// at its own — and the answer: the past sessions' cumulative regular volumes at that offset on
/// the session's share count, or `(cause, number, why)` (the book's refusals, and
/// `RVOL_TOD_SHARE_ACTIONS_UNREADABLE` when the share ledger could not be read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodBaseline {
    /// The session (its market-local date).
    pub session: NaiveDate,
    /// The cutoff the book was read as of: the session's regular open.
    pub cutoff_ns: i64,
    /// The offset into the session the volumes are at.
    pub elapsed_ns: i64,
    /// The book's answer.
    pub past: Result<Vec<i64>, (&'static str, i64, String)>,
}

/// The sector's peers as the host's books answer them for `rs_3m_vs_sector_pp` (de 2026-10-15):
/// the window they were read over — the instrument's own RS window, which the layer reads again
/// and compares — and each peer's cap and window return on its adjusted series.
#[derive(Clone, Debug, PartialEq)]
pub struct SectorPeers {
    /// The window `(start, end)` the peers' returns are over, UTC ns.
    pub window: (i64, i64),
    /// Each peer with a cap and a return: `(cap, return %)`; the instrument itself left out.
    pub peers: Vec<(f64, f64)>,
}

/// The 3-month RS inputs of an instrument as the host's books answer them (de 2026-10-15):
/// its continuous adjusted `D1` as of the instant (`price_basis().series(..).last_segment()`),
/// the index its market RS reads (board benchmarks where the market names them) with that
/// index's `D1`, and its sector's peers — each with the host's cause where it has none.
#[derive(Clone, Debug, PartialEq)]
pub struct RsInputs {
    /// The instrument's continuous adjusted `D1`, oldest first.
    pub own_adjusted_d1: Vec<Bar>,
    /// The index id and its `D1`, or why there is none (`INDEX_UNNAMED`, `BOARD_UNKNOWN`,
    /// `BOARD_UNBENCHMARKED`).
    pub index: Result<(String, Vec<Bar>), Missing>,
    /// The sector's peers, or why there are none (`SECTOR_UNMAPPED`).
    pub sector_peers: Result<SectorPeers, Missing>,
}

/// What the host's KR flow books answer of an instrument (shapes agreed with de 2026-10-15).
#[derive(Clone, Debug, PartialEq)]
pub struct KrFlows {
    /// The investor flows window.
    pub investor: InvestorFlow,
    /// `kr_pgm_stk`'s net traded value row.
    pub program_net: FeatureAnswer,
    /// `kr_pgm_stk`'s session traded value row.
    pub program_traded: FeatureAnswer,
    /// `kr_ssts`'s short-sale shares row.
    pub short_qty: FeatureAnswer,
    /// `kr_ssts`'s session volume row.
    pub short_volume: FeatureAnswer,
    /// The margin balances.
    pub margin: MarginBalances,
}

/// How an instrument's sector picks its sector index (the host's
/// `regime_basis::SectorIndexPick`, `RegimeBasisTable::sector_index_of`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SectorPick {
    /// The table names it.
    Index(String),
    /// The market's table declares no sector index at all.
    NotDeclared,
    /// The owner has not approved the tables (`sector_indexes_approved`).
    NotApproved,
    /// The instrument's sector (or code) is one the table names no index for.
    Unnamed(String),
}

/// One sector-context lane — a sector index or the basis it is measured against — as a decision
/// may read it (the host's `regime_basis::LaneRead`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IndexLane {
    /// Its bars of the sessions before the instant's local date, each read after its generation
    /// committed (the host's read lag), oldest first, one per session.
    pub bars: Vec<Bar>,
    /// The newest refused session of the window the decision could know, with why: a lane with
    /// one is not read.
    pub refused: Option<(NaiveDate, String)>,
}

/// Whether today's sector index partition was read (the host's `sector_index::SectorIndexState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectorIndexState {
    /// Today's partition was read (it may hold no row yet).
    Read,
    /// The runner reads no such dataset.
    NoSource,
    /// The partition could not be read.
    Unreadable,
}

/// One index's newest knowable row today, as the record rows read it
/// (`stock_stream::sector_index::SectorIndexRow`; values verbatim).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectorIndexRow {
    /// The answer's receipt.
    pub ts_ns: i64,
    /// `KOSPI` or `KOSDAQ` (KR), `US` (an index ETF).
    pub board: String,
    /// `bstp_nmix_prdy_ctrt`: signed percent from the previous close.
    pub day_change_pct: Option<String>,
    /// `ascn_issu_cnt`: members up today.
    pub advancers: Option<String>,
    /// `down_issu_cnt`: members down today.
    pub decliners: Option<String>,
    /// `stnr_issu_cnt`: members unchanged.
    pub unchanged: Option<String>,
    /// `uplm_issu_cnt`: members at the upper limit.
    pub limit_up: Option<String>,
}

/// The sector indexes knowable at the supply's instant (the host's `sector_index::SectorIndexBook`):
/// per index id, its newest row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectorIndexBook {
    /// Whether the partition was read.
    pub state: SectorIndexState,
    /// Index id → its newest knowable row.
    pub rows: BTreeMap<String, SectorIndexRow>,
}

/// A market's sector context inputs where the deployment has a basis table (shapes agreed with de
/// 2026-10-15): the table's sector indexes with their lanes as the basis book holds them (an
/// empty lane where it holds none; no index at all when it holds no lanes), the market basis's id
/// and lane, and today's sector index rows.
#[derive(Clone, Debug, PartialEq)]
pub struct SectorIndexes {
    /// The table's sector indexes of the market and their lanes.
    pub indexes: Vec<(String, IndexLane)>,
    /// The market basis's id and lane.
    pub basis: (String, IndexLane),
    /// Today's index rows.
    pub book: SectorIndexBook,
}

/// A market calendar the supply reads against (the host's boot calendar).
#[derive(Clone)]
struct CalendarHandle(Arc<dyn MarketCalendar + Send + Sync>);

impl core::fmt::Debug for CalendarHandle {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}@{}", self.0.market(), self.0.revision())
    }
}

/// One instrument's story run (`plan/impl/FLOW-1018.md` §1-3, features set `scrin_story`, the
/// runner's reading of its latest knowable run): the session it judged and each column's value, or
/// why it has none (its component's cause).
#[derive(Clone, Debug, PartialEq)]
pub struct StoryRun {
    /// The session the run judged.
    pub session: NaiveDate,
    /// `scrin_story__<field>` by field: the value, or the cause it has none.
    pub columns: BTreeMap<String, Result<f64, String>>,
}

/// The lanes and facts of one supply (module doc).
#[derive(Clone, Debug, Default)]
pub struct Sources {
    bars: HashMap<(MarketId, String, Timeframe), Vec<HeldBar>>,
    session_activity: HashMap<(MarketId, String), SessionActivity>,
    market_event_ns: HashMap<(MarketId, String), i64>,
    broker_truth: Option<HashMap<(MarketId, String), TruthStamp>>,
    quotes: HashMap<(MarketId, String), QuoteObservation>,
    quote_max_age_ns: Option<i64>,
    vi: HashMap<(MarketId, String), ViSource>,
    designation: HashMap<(MarketId, String), DesignationSource>,
    extended: HashMap<(MarketId, String, String), ExtendedTape>,
    open_estimate: HashMap<(MarketId, String), Result<OpenEstimate, OpenEstimateGap>>,
    facts: HashMap<(MarketId, String, String), FactSnapshot>,
    sessions: HashMap<MarketId, Vec<(i64, i64)>>,
    disclosures: HashMap<(MarketId, String), DisclosureSource>,
    m1_received: HashMap<(MarketId, String, NaiveDate), i64>,
    ranks: HashMap<MarketId, Arc<RankView>>,
    book_flow: HashMap<(MarketId, String), BookFlow>,
    asks: HashMap<(MarketId, String), Price>,
    sector_members: HashMap<MarketId, Arc<Vec<SectorMember>>>,
    kr_flows: HashMap<(MarketId, String), KrFlows>,
    tod_baselines: HashMap<(MarketId, String), TodBaseline>,
    rs: HashMap<(MarketId, String), RsInputs>,
    sector_indexes: HashMap<MarketId, Arc<SectorIndexes>>,
    sector_picks: HashMap<(MarketId, String), Option<SectorPick>>,
    calendars: HashMap<MarketId, CalendarHandle>,
    kr_list_receipts: Option<Arc<Vec<ListReceipt>>>,
    story: HashMap<(MarketId, String), Result<StoryRun, crate::score_inputs::Missing>>,
    grade_records: HashMap<(MarketId, String), stock_strategy::playbook::profile::StockGradeRecord>,
    ai_readings: HashMap<(MarketId, String), stock_strategy::playbook::ai_selection::AiReading>,
    earnings: HashMap<(MarketId, String), stock_strategy::playbook::earnings::EarningsReading>,
    select_readings: HashMap<(MarketId, String), stock_strategy::candidate_tags::SelectReading>,
    minute_flow: HashMap<(MarketId, String), Result<Option<MinuteFlow>, String>>,
    tod_profiles: HashMap<(MarketId, String), TodProfiles>,
}

impl Sources {
    /// The instrument's completed `timeframe` bars, oldest first.
    pub fn set_bars(
        &mut self,
        market: MarketId,
        instrument: &str,
        timeframe: Timeframe,
        bars: Vec<HeldBar>,
    ) {
        self.bars
            .insert((market, instrument.to_owned(), timeframe), bars);
    }

    /// The instrument's activity in the session of the supply's instant.
    pub fn set_session_activity(
        &mut self,
        market: MarketId,
        instrument: &str,
        activity: SessionActivity,
    ) {
        self.session_activity
            .insert((market, instrument.to_owned()), activity);
    }

    /// The instrument's last material market event, UTC ns (the host's
    /// `InstrumentGates::market_event_ns`, the §17 age axis).
    pub fn set_market_event(&mut self, market: MarketId, instrument: &str, at_ns: i64) {
        self.market_event_ns
            .insert((market, instrument.to_owned()), at_ns);
    }

    /// The account's broker reconciliation rows, read (a supply without them states no truth).
    pub fn set_broker_truth(
        &mut self,
        rows: impl IntoIterator<Item = (MarketId, String, TruthStamp)>,
    ) {
        self.broker_truth = Some(
            rows.into_iter()
                .map(|(market, instrument, stamp)| ((market, instrument), stamp))
                .collect(),
        );
    }

    /// The instrument's quote (none set = no quote).
    pub fn set_quote(&mut self, market: MarketId, instrument: &str, quote: QuoteObservation) {
        self.quotes.insert((market, instrument.to_owned()), quote);
    }

    /// The runner's quote age limit (`quote_max_age_ns`, its configuration).
    pub fn set_quote_max_age_ns(&mut self, max_age_ns: i64) {
        self.quote_max_age_ns = Some(max_age_ns);
    }

    /// The instrument's VI answers or why none (KR).
    pub fn set_vi(&mut self, market: MarketId, instrument: &str, vi: ViSource) {
        self.vi.insert((market, instrument.to_owned()), vi);
    }

    /// The instrument's designation fields or why none (KR).
    pub fn set_designation(
        &mut self,
        market: MarketId,
        instrument: &str,
        designation: DesignationSource,
    ) {
        self.designation
            .insert((market, instrument.to_owned()), designation);
    }

    /// The instrument's extended `session` (`KRX_AFTER_MARKET`, `NXT_PRE`, `NXT_AFTER`, `US_PRE`,
    /// `US_AFTER`) — its minutes or why none.
    pub fn set_extended(
        &mut self,
        market: MarketId,
        instrument: &str,
        session: &str,
        tape: ExtendedTape,
    ) {
        self.extended
            .insert((market, instrument.to_owned(), session.to_owned()), tape);
    }

    /// The instrument's open estimate before the open (FIX-1025 D5) — KR the KRX opening call's
    /// expected price, the US the pre-market's last minute — with its clocks, or why none.
    pub fn set_open_estimate(
        &mut self,
        market: MarketId,
        instrument: &str,
        estimate: Result<OpenEstimate, OpenEstimateGap>,
    ) {
        self.open_estimate
            .insert((market, instrument.to_owned()), estimate);
    }

    /// The instrument's open estimate as handed; `None` = not handed.
    #[must_use]
    pub fn open_estimate(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&Result<OpenEstimate, OpenEstimateGap>> {
        self.open_estimate.get(&(market, instrument.to_owned()))
    }

    /// The instrument's fact of `capability` (`STRUCTURE.BREAKOUT` …) as the view holds it.
    pub fn set_fact(
        &mut self,
        market: MarketId,
        instrument: &str,
        capability: &str,
        fact: FactSnapshot,
    ) {
        self.facts
            .insert((market, instrument.to_owned(), capability.to_owned()), fact);
    }

    /// The market's regular sessions `(start, end)`, UTC ns, ascending — from one at or before
    /// the earliest candidate's ready through the decision instant's (the calendar's
    /// `session_interval` per day).
    pub fn set_sessions(&mut self, market: MarketId, sessions: Vec<(i64, i64)>) {
        self.sessions.insert(market, sessions);
    }

    /// What the instrument's M1 lane of one session was received through, UTC ns (lead 6e V7
    /// 2026-10-14, per session the same day): every minute of that session ending at or before it
    /// was received, so a minute missing there traded nothing; a later one may not be collected
    /// yet. The collector's tape writes no row for a minute that traded nothing, so the lane alone
    /// cannot tell that from one not received: the receipt is the collector's
    /// `bars_rest_coverage` (instrument, `through_end_ns`, committed with the bars), read by the
    /// runner's tail as of the instant — per `session_date`, the session's local date in the
    /// market's zone (`stock_data::calendar::session::local_datetime`), the later of that day's
    /// newest M1 bar end and its newest coverage (de 5f61b39da). One receipt for the lane would
    /// read a session the collector left part-way (stopped at 14:00 yesterday) as received, its
    /// missing minutes as no trade — a false low. A session stated none (a day before that
    /// coverage, a replay of one) = the tag's roll-up rule (`rolled_m1`), never a gap.
    pub fn set_m1_received_through(
        &mut self,
        market: MarketId,
        instrument: &str,
        session_date: NaiveDate,
        through_ns: i64,
    ) {
        self.m1_received
            .insert((market, instrument.to_owned(), session_date), through_ns);
    }

    /// The instrument's disclosure inputs at the supply's instant.
    pub fn set_disclosures(
        &mut self,
        market: MarketId,
        instrument: &str,
        disclosures: DisclosureSource,
    ) {
        self.disclosures
            .insert((market, instrument.to_owned()), disclosures);
    }

    /// The market's ranking lists at the supply's instant (`snapshot_ns` their newest receipt).
    pub fn set_ranks(&mut self, market: MarketId, ranks: RankView) {
        self.ranks.insert(market, Arc::new(ranks));
    }

    /// The instrument's newest book and its session flow as their readers answered them (each
    /// with its own `as_of_ns`).
    pub fn set_book_flow(&mut self, market: MarketId, instrument: &str, book_flow: BookFlow) {
        self.book_flow
            .insert((market, instrument.to_owned()), book_flow);
    }

    /// The instrument's best ask at the supply's instant (the preflight quote's) — what
    /// `entry_pivot_distance_pct` reads.
    pub fn set_quote_ask(&mut self, market: MarketId, instrument: &str, ask: Price) {
        self.asks.insert((market, instrument.to_owned()), ask);
    }

    /// What the host's KR flow books answer of the instrument (each answer with its own as-of:
    /// the covered session, the rows' `ts`, the margin points' receipts).
    pub fn set_kr_flows(&mut self, market: MarketId, instrument: &str, flows: KrFlows) {
        self.kr_flows.insert((market, instrument.to_owned()), flows);
    }

    /// The time-of-day baseline the host's regular-session book answered for the instrument (its
    /// session, cutoff and offset with it).
    pub fn set_tod_baseline(&mut self, market: MarketId, instrument: &str, baseline: TodBaseline) {
        self.tod_baselines
            .insert((market, instrument.to_owned()), baseline);
    }

    /// The instrument's 3-month RS inputs (its adjusted series is as of the supply's instant).
    pub fn set_rs(&mut self, market: MarketId, instrument: &str, rs: RsInputs) {
        self.rs.insert((market, instrument.to_owned()), rs);
    }

    /// The instrument's story run (FLOW-1018 §1-3), or why there is none (no features lake, an
    /// unresolved symbol, no run knowable).
    pub fn set_story(
        &mut self,
        market: MarketId,
        instrument: &str,
        run: Result<StoryRun, crate::score_inputs::Missing>,
    ) {
        self.story.insert((market, instrument.to_owned()), run);
    }

    /// The instrument's trade flow of the session by minute (FLOW-1018 §1-7 '프로필'), as the host's
    /// flow reader answered it: `Ok(None)` = no row committed today, `Err` = the read failed (its
    /// text); not handed = not read.
    pub fn set_minute_flow(
        &mut self,
        market: MarketId,
        instrument: &str,
        flow: Result<Option<MinuteFlow>, String>,
    ) {
        self.minute_flow
            .insert((market, instrument.to_owned()), flow);
    }

    /// The instrument's trade flow by minute as handed; `None` = not handed.
    #[must_use]
    pub fn minute_flow(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&Result<Option<MinuteFlow>, String>> {
        self.minute_flow.get(&(market, instrument.to_owned()))
    }

    /// The instrument's past sessions' profiles for today's session (FLOW-1018 §1-7 '프로필', G2
    /// strategy audit M4), as the host's derivation answered them.
    pub fn set_tod_profiles(&mut self, market: MarketId, instrument: &str, tod: TodProfiles) {
        self.tod_profiles
            .insert((market, instrument.to_owned()), tod);
    }

    /// The instrument's profiles as handed; `None` = not handed.
    #[must_use]
    pub fn tod_profiles(&self, market: MarketId, instrument: &str) -> Option<&TodProfiles> {
        self.tod_profiles.get(&(market, instrument.to_owned()))
    }

    /// The instrument's story run as handed; `None` = not handed.
    pub(crate) fn story(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&Result<StoryRun, crate::score_inputs::Missing>> {
        self.story.get(&(market, instrument.to_owned()))
    }

    /// The instrument's grade-fill record (2026-10-28, `stock-analysis grade-inputs`), when the
    /// host read one: the planner prefers it to the story run's grade when it is no older.
    pub fn set_grade_record(
        &mut self,
        market: MarketId,
        instrument: &str,
        record: stock_strategy::playbook::profile::StockGradeRecord,
    ) {
        self.grade_records
            .insert((market, instrument.to_owned()), record);
    }

    /// The instrument's grade-fill record as handed; `None` = none.
    #[must_use]
    pub fn grade_record(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&stock_strategy::playbook::profile::StockGradeRecord> {
        self.grade_records.get(&(market, instrument.to_owned()))
    }

    /// What the AI selection file of the decision's session says of the instrument
    /// (`ai_selection.v1`, `plan/impl/DESK-1101-RUN.md` I-4), when the host read one: the planner
    /// admits a new entry by it after every other gate; nothing else reads it.
    pub fn set_ai_reading(
        &mut self,
        market: MarketId,
        instrument: &str,
        reading: stock_strategy::playbook::ai_selection::AiReading,
    ) {
        self.ai_readings
            .insert((market, instrument.to_owned()), reading);
    }

    /// OVERHAUL-1103 O-17: what the host read of the instrument's earnings events at the decision
    /// (`earnings_events.v1` through the market calendar, with the deploy's policy): the planner
    /// gates a new entry by it; nothing else reads it.
    pub fn set_earnings(
        &mut self,
        market: MarketId,
        instrument: &str,
        reading: stock_strategy::playbook::earnings::EarningsReading,
    ) {
        self.earnings
            .insert((market, instrument.to_owned()), reading);
    }

    /// The instrument's earnings reading as handed; `None` = not read.
    #[must_use]
    pub fn earnings(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&stock_strategy::playbook::earnings::EarningsReading> {
        self.earnings.get(&(market, instrument.to_owned()))
    }

    /// The instrument's AI selection reading as handed; `None` = no file read for the session.
    #[must_use]
    pub fn ai_reading(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&stock_strategy::playbook::ai_selection::AiReading> {
        self.ai_readings.get(&(market, instrument.to_owned()))
    }

    /// The selection run's reading of the instrument (`scrin_select`, its D3 filter — SB-16), when
    /// the host read one (OVERHAUL-1103 O-18): a package that declares `[entry] d3_filter_markets`
    /// refuses a new D3 entry on its hit; nothing else on the decision path reads it.
    pub fn set_select_reading(
        &mut self,
        market: MarketId,
        instrument: &str,
        reading: stock_strategy::candidate_tags::SelectReading,
    ) {
        self.select_readings
            .insert((market, instrument.to_owned()), reading);
    }

    /// The instrument's selection run reading as handed; `None` = not read.
    #[must_use]
    pub fn select_reading(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&stock_strategy::candidate_tags::SelectReading> {
        self.select_readings.get(&(market, instrument.to_owned()))
    }

    /// The market's sector context inputs — only where the deployment has a basis table (none:
    /// no sector context, the rows read the members).
    pub fn set_sector_indexes(&mut self, market: MarketId, indexes: SectorIndexes) {
        self.sector_indexes.insert(market, Arc::new(indexes));
    }

    /// The table's pick for the instrument's sector key (KR its sector code, US its sector);
    /// `None` = the instrument has no key.
    pub fn set_sector_pick(
        &mut self,
        market: MarketId,
        instrument: &str,
        pick: Option<SectorPick>,
    ) {
        self.sector_picks
            .insert((market, instrument.to_owned()), pick);
    }

    /// The KR DART day-list receipts (market-wide, each with its receipt instants): what states a
    /// decision day's filing list read whole.
    pub fn set_kr_list_receipts(&mut self, receipts: Vec<ListReceipt>) {
        self.kr_list_receipts = Some(Arc::new(receipts));
    }

    /// The market's calendar (the host's boot calendar): the stale rule, today's session.
    pub fn set_calendar(&mut self, calendar: Arc<dyn MarketCalendar + Send + Sync>) {
        self.calendars
            .insert(calendar.market(), CalendarHandle(calendar));
    }

    /// The market's universe as sector heat reads it: each member's atlas sector, cap, change
    /// today, sector-return window and whether a fresh list names it (the host's rows,
    /// `score_inputs::SectorMember`).
    pub fn set_sector_members(&mut self, market: MarketId, members: Vec<SectorMember>) {
        self.sector_members.insert(market, Arc::new(members));
    }

    /// The sources of one instrument, with its market's sessions and the quote age limit — what
    /// one subject's supply reads, without copying an account's every instrument (de's runner: one
    /// `Sources` per account and tick, one supply per decision). The broker truth keeps whether it
    /// was read: read, the instrument's row (none = an empty read); unread, unread.
    pub fn subset(&self, market: MarketId, instrument: &str) -> Sources {
        let key = (market, instrument.to_owned());
        Sources {
            bars: self
                .bars
                .iter()
                .filter(|((m, i, _), _)| *m == market && i == instrument)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            session_activity: one(&self.session_activity, &key),
            market_event_ns: one(&self.market_event_ns, &key),
            broker_truth: self.broker_truth.as_ref().map(|rows| one(rows, &key)),
            quotes: one(&self.quotes, &key),
            quote_max_age_ns: self.quote_max_age_ns,
            vi: one(&self.vi, &key),
            designation: one(&self.designation, &key),
            extended: self
                .extended
                .iter()
                .filter(|((m, i, _), _)| *m == market && i == instrument)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            open_estimate: one(&self.open_estimate, &key),
            facts: self
                .facts
                .iter()
                .filter(|((m, i, _), _)| *m == market && i == instrument)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            sessions: self
                .sessions
                .get(&market)
                .map(|sessions| HashMap::from([(market, sessions.clone())]))
                .unwrap_or_default(),
            disclosures: one(&self.disclosures, &key),
            m1_received: self
                .m1_received
                .iter()
                .filter(|((m, i, _), _)| *m == market && i == instrument)
                .map(|(k, v)| (k.clone(), *v))
                .collect(),
            ranks: self
                .ranks
                .get(&market)
                .map(|ranks| HashMap::from([(market, Arc::clone(ranks))]))
                .unwrap_or_default(),
            book_flow: one(&self.book_flow, &key),
            asks: one(&self.asks, &key),
            sector_members: self
                .sector_members
                .get(&market)
                .map(|members| HashMap::from([(market, Arc::clone(members))]))
                .unwrap_or_default(),
            kr_flows: one(&self.kr_flows, &key),
            tod_baselines: one(&self.tod_baselines, &key),
            rs: one(&self.rs, &key),
            sector_indexes: self
                .sector_indexes
                .get(&market)
                .map(|indexes| HashMap::from([(market, Arc::clone(indexes))]))
                .unwrap_or_default(),
            sector_picks: one(&self.sector_picks, &key),
            calendars: self
                .calendars
                .get(&market)
                .map(|calendar| HashMap::from([(market, calendar.clone())]))
                .unwrap_or_default(),
            kr_list_receipts: self.kr_list_receipts.clone(),
            story: one(&self.story, &key),
            grade_records: one(&self.grade_records, &key),
            ai_readings: one(&self.ai_readings, &key),
            earnings: one(&self.earnings, &key),
            select_readings: one(&self.select_readings, &key),
            minute_flow: one(&self.minute_flow, &key),
            tod_profiles: one(&self.tod_profiles, &key),
        }
    }

    /// The instrument's `timeframe` lane, all of it.
    pub(crate) fn bars(
        &self,
        market: MarketId,
        instrument: &str,
        timeframe: Timeframe,
    ) -> Option<&[HeldBar]> {
        self.bars
            .get(&(market, instrument.to_owned(), timeframe))
            .map(Vec::as_slice)
    }

    /// The instrument's session activity.
    pub(crate) fn session_activity(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&SessionActivity> {
        self.session_activity.get(&(market, instrument.to_owned()))
    }

    /// The account's broker reconciliation rows, when read.
    pub(crate) fn broker_truth(&self) -> Option<&HashMap<(MarketId, String), TruthStamp>> {
        self.broker_truth.as_ref()
    }

    /// The instrument's quote.
    pub(crate) fn quote(&self, market: MarketId, instrument: &str) -> Option<&QuoteObservation> {
        self.quotes.get(&(market, instrument.to_owned()))
    }

    /// The runner's quote age limit.
    pub(crate) fn quote_max_age_ns(&self) -> Option<i64> {
        self.quote_max_age_ns
    }

    /// The instrument's VI answers.
    pub(crate) fn vi(&self, market: MarketId, instrument: &str) -> Option<&ViSource> {
        self.vi.get(&(market, instrument.to_owned()))
    }

    /// The instrument's designation fields.
    pub(crate) fn designation(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&DesignationSource> {
        self.designation.get(&(market, instrument.to_owned()))
    }

    /// The instrument's extended session.
    pub(crate) fn extended(
        &self,
        market: MarketId,
        instrument: &str,
        session: &str,
    ) -> Option<&ExtendedTape> {
        self.extended
            .get(&(market, instrument.to_owned(), session.to_owned()))
    }

    /// The instrument's fact of `capability`.
    pub(crate) fn fact(
        &self,
        market: MarketId,
        instrument: &str,
        capability: &str,
    ) -> Option<&FactSnapshot> {
        self.facts
            .get(&(market, instrument.to_owned(), capability.to_owned()))
    }

    /// What the instrument's M1 lane of the session on `session_date` was received through.
    pub(crate) fn m1_received_through(
        &self,
        market: MarketId,
        instrument: &str,
        session_date: NaiveDate,
    ) -> Option<i64> {
        self.m1_received
            .get(&(market, instrument.to_owned(), session_date))
            .copied()
    }

    /// The instrument's disclosure inputs.
    pub(crate) fn disclosures(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<&DisclosureSource> {
        self.disclosures.get(&(market, instrument.to_owned()))
    }

    /// The market's regular sessions.
    pub(crate) fn sessions(&self, market: MarketId) -> Option<&[(i64, i64)]> {
        self.sessions.get(&market).map(Vec::as_slice)
    }

    /// The market's ranking lists.
    pub(crate) fn ranks(&self, market: MarketId) -> Option<&RankView> {
        self.ranks.get(&market).map(Arc::as_ref)
    }

    /// The instrument's book and flow.
    pub(crate) fn book_flow(&self, market: MarketId, instrument: &str) -> Option<&BookFlow> {
        self.book_flow.get(&(market, instrument.to_owned()))
    }

    /// The instrument's best ask.
    pub(crate) fn quote_ask(&self, market: MarketId, instrument: &str) -> Option<Price> {
        self.asks.get(&(market, instrument.to_owned())).copied()
    }

    /// The market's universe rows.
    pub(crate) fn sector_members(&self, market: MarketId) -> Option<&[SectorMember]> {
        self.sector_members
            .get(&market)
            .map(|members| members.as_slice())
    }

    /// The instrument's KR flow answers.
    pub(crate) fn kr_flows(&self, market: MarketId, instrument: &str) -> Option<&KrFlows> {
        self.kr_flows.get(&(market, instrument.to_owned()))
    }

    /// The instrument's time-of-day baseline answer.
    pub(crate) fn tod_baseline(&self, market: MarketId, instrument: &str) -> Option<&TodBaseline> {
        self.tod_baselines.get(&(market, instrument.to_owned()))
    }

    /// The instrument's 3-month RS inputs.
    pub(crate) fn rs(&self, market: MarketId, instrument: &str) -> Option<&RsInputs> {
        self.rs.get(&(market, instrument.to_owned()))
    }

    /// The market's sector context inputs (only where the deployment has a basis table).
    pub(crate) fn sector_indexes(&self, market: MarketId) -> Option<&SectorIndexes> {
        self.sector_indexes.get(&market).map(Arc::as_ref)
    }

    /// The instrument's sector pick: `None` = not handed, `Some(None)` = the instrument has no key.
    pub(crate) fn sector_pick(
        &self,
        market: MarketId,
        instrument: &str,
    ) -> Option<Option<&SectorPick>> {
        self.sector_picks
            .get(&(market, instrument.to_owned()))
            .map(Option::as_ref)
    }

    /// The market's calendar.
    pub(crate) fn calendar(&self, market: MarketId) -> Option<&dyn MarketCalendar> {
        self.calendars
            .get(&market)
            .map(|calendar| calendar.0.as_ref() as &dyn MarketCalendar)
    }

    /// The KR DART day-list receipts (empty when not handed).
    pub(crate) fn kr_list_receipts(&self) -> &[ListReceipt] {
        self.kr_list_receipts
            .as_deref()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// The instrument's last material market event, UTC ns.
    pub(crate) fn market_event_ns(&self, market: MarketId, instrument: &str) -> Option<i64> {
        self.market_event_ns
            .get(&(market, instrument.to_owned()))
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: i64 = 1_000_000_000;

    fn estimate(as_of_ns: i64, received_ns: i64) -> OpenEstimate {
        OpenEstimate {
            price: Price::new(71_500, 0).expect("a price"),
            volume: Some(1_000),
            as_of_ns,
            received_ns,
            source: OpenEstimateSource::KrxExpected,
        }
    }

    /// FIX-1025 D5: an estimate's age runs from its as-of instant once it is knowable; before its
    /// receipt it is no estimate at all, and past the age limit it is not fresh.
    #[test]
    fn an_open_estimate_is_fresh_from_its_receipt_within_its_age_limit() {
        let read = estimate(100 * SECOND, 101 * SECOND);
        assert_eq!(read.age_ns(100 * SECOND), None, "not received yet");
        assert_eq!(read.age_ns(101 * SECOND), Some(SECOND));
        assert!(read.fresh_at(101 * SECOND, 30 * SECOND));
        assert!(read.fresh_at(130 * SECOND, 30 * SECOND));
        assert!(
            !read.fresh_at(131 * SECOND, 30 * SECOND),
            "older than the limit"
        );
        assert!(
            !read.fresh_at(100 * SECOND, 30 * SECOND),
            "not knowable yet"
        );
    }

    /// The knowable minutes of a session: from its start, ended and received by the instant, per
    /// minute the highest revision — what the low and the US open estimate both read.
    #[test]
    fn the_knowable_minutes_are_ended_received_and_the_highest_revision() {
        const M: i64 = 60 * SECOND;
        let minute = |ts: i64, close: i64, received: i64, revision: u32| ExtendedMinute {
            ts_ns: ts * M,
            low: Price::new(close, 2).expect("a price"),
            close: Price::new(close, 2).expect("a price"),
            volume: 10,
            received_ns: received * M,
            revision,
        };
        let minutes = [
            minute(9, 100, 10, 0),
            minute(10, 101, 11, 0),
            minute(10, 102, 12, 1),
            minute(11, 103, 12, 0),
            minute(12, 104, 14, 0),
        ];
        let read = knowable_minutes(10 * M, &minutes, 12 * M);
        let closes: Vec<(i64, i64)> = read
            .values()
            .map(|minute| (minute.ts_ns / M, minute.close.raw()))
            .collect();
        assert_eq!(
            closes,
            [(10, 102), (11, 103)],
            "minute 9 is before the start, 12 is still running and not received"
        );
        assert_eq!(knowable_minutes(10 * M, &minutes, 11 * M + 1).len(), 1);
    }

    /// The estimate or why none rides with one instrument's sources (`subset`), never another's;
    /// not handed reads as not handed.
    #[test]
    fn an_open_estimate_or_its_gap_rides_with_the_instruments_subset() {
        let mut sources = Sources::default();
        sources.set_open_estimate(MarketId::Kr, "005930", Ok(estimate(SECOND, SECOND)));
        let zero = OpenEstimateGap::Zero {
            received_ns: SECOND,
        };
        sources.set_open_estimate(MarketId::Kr, "000660", Err(zero.clone()));
        let one = sources.subset(MarketId::Kr, "005930");
        assert_eq!(
            one.open_estimate(MarketId::Kr, "005930"),
            Some(&Ok(estimate(SECOND, SECOND)))
        );
        assert_eq!(one.open_estimate(MarketId::Kr, "000660"), None);
        assert_eq!(
            sources
                .subset(MarketId::Kr, "000660")
                .open_estimate(MarketId::Kr, "000660"),
            Some(&Err(zero))
        );
        assert_eq!(sources.open_estimate(MarketId::Us, "AAPL"), None);
    }
}
