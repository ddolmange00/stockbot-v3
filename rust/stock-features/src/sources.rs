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
//! the account's broker reconciliation rows, the quotes, the VI answers, the designation fields and
//! the extended sessions' minutes as the runner's readers answer them (their types here, the host
//! maps).
//! The supply reads a lane only up to its instant ([`crate::AsOf`]): a bar ending after it is not
//! read.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use stock_data::bar::Bar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{Feed, Input};
use stock_strategy::disclosure::PolledFiling;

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

/// One extended-session minute (the host's `bars_rest_ext` / `bars_nxt` rows, the fields the low
/// reads).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedMinute {
    /// The minute's start, UTC ns.
    pub ts_ns: i64,
    /// Its low.
    pub low: Price,
    /// Its volume.
    pub volume: i64,
    /// When this process received it (its ingestion, else its generation's commit), UTC ns.
    pub received_ns: i64,
    /// Its correction count.
    pub revision: u32,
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
    facts: HashMap<(MarketId, String, String), FactSnapshot>,
    sessions: HashMap<MarketId, Vec<(i64, i64)>>,
    disclosures: HashMap<(MarketId, String), DisclosureSource>,
    m1_received: HashMap<(MarketId, String, NaiveDate), i64>,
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

    /// The instrument's last material market event, UTC ns.
    pub(crate) fn market_event_ns(&self, market: MarketId, instrument: &str) -> Option<i64> {
        self.market_event_ns
            .get(&(market, instrument.to_owned()))
            .copied()
    }
}
