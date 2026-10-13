//! The `STRATEGY.md` §2 US universe a discovery must belong to before it
//! becomes a candidate (owner 2026-10-05) — the floors of the one rule the
//! monthly universe file is built with ([`us_floors`]: market cap 3억 USD, the
//! 20-session average official traded value 1,000만 USD), as the runner reads
//! them when the discovery planner signals (`runner.rs` `decision_inputs`).
//!
//! The rule's listing half — a common stock on a venue KIS can address — is
//! the deployment's: the universe file it deploys was built by the same rule
//! (`crate::us_universe`, which applies [`us_universe`] whole), and the deploy
//! refuses a venue KIS cannot address, so every US instrument the runner
//! holds is listed so. The gate stands before a new entry only: managing a
//! held lot never passes it.
//!
//! [`us_universe`]: stock_strategy::us_universe::us_universe
//!
//! # What is read, for a detection made on the `D1` bar of session `L`
//!
//! `L` is the latest session completed at the detection's instant
//! (`universe_gate::completed_session`), as for KR.
//!
//! | input | reading |
//! |---|---|
//! | the window | the [`US_ADV_SESSIONS`] sessions ending at `L` on the boot calendar ([`session_window`]); each session's completed `D1` bar in the store, knowable at the decision ([`window_from_store`]) — the store holds no no-trade statement, so a session without a bar is not known and the average is not ready |
//! | a session's official value | the bar's own; for a bar of a trade without one, the value observed beside it ([`DailyValueBook`], `daily_values.rs`) knowable at the decision (staged 15 minutes before it, the reference book's grace) — the bar's own statement wins, and where both state the session they are compared, not chosen between |
//! | market cap | the NASDAQ screener's as of `L`, knowable at the decision ([`us_cap`], the reference book the §3-3 grade reads) |
//! | the average | the mean over the sessions of a known official value, `n` of the window, judged when `n ≥ 5` ([`us_floors_min`] with [`US_GATE_ADV_MIN_SESSIONS`]: owner decision 2026-10-13 05:0x for both markets, the KR gate's rule — a new listing is often a mover); every verdict states `TURNOVER_MEAN_N:<n>` (an admission on `TickReport::universe_admitted`), `n < 5` is `NOT_READY` with `TURNOVER_HISTORY_SHORT:<n>` ([`detail`]) |
//!
//! The one difference from the producer's reading: the producer reads the
//! lake's coverage beside the bars and counts a session the source stated
//! without a trade as 0, where this gate has no statement and reads it as not
//! known. The US daily lake states no such session (its lineage of 2026-06 to
//! 2026-10 holds none), so the two read the same windows; were it to, a quiet
//! session would be left out of the gate's mean (not counted 0) until it
//! leaves the window. The producer still needs every one of the 20 sessions
//! ([`us_floors`]): until it reads `n ≥ 5` too, a listing younger than the
//! window is not in the universe file and never reaches this gate.
//!
//! [`us_floors`]: stock_strategy::us_universe::us_floors
//!
//! A floor failed or an input not known leaves the discovery out with the
//! reason — never a pass; a discovery left out signals again at its next view.
//! The exclusion speaks the KR gate's vocabulary ([`exclusion_code`]: one code
//! per floor, `NOT_READY` for an input not known), so a tick's exclusions read
//! the same across markets; the rule's own verdict codes are the universe
//! file's evidence.

use chrono::NaiveDate;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_strategy::us_universe::{
    US_ADV_SESSIONS, US_GATE_ADV_MIN_SESSIONS, US_MIN_ADV_USD, US_MIN_MARKET_CAP_USD, UsReading,
    UsVerdict, WindowSession, session_window, us_floors_min,
};

use super::BarStore;
use super::daily_values::{Comparison, DailyValue, DailyValueBook, bar_value, filled};
use super::derive_reference::{ReferenceBook, ReferenceSource};

/// One instrument's window as the floors read it, with what the book did
/// beside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    /// The sessions, oldest first.
    pub sessions: Vec<WindowSession>,
    /// The book's values that gave a bar of a trade its official value, by
    /// session.
    pub side_valued: Vec<(NaiveDate, DailyValue)>,
    /// The sessions both the bar and the book stated.
    pub compared: Vec<Comparison>,
}

/// The window's sessions of `instrument` (of `market`) from the completed
/// `D1` bars of `bars` knowable at `cutoff_ns`: a session with a bar is
/// traded — its official value the bar's own, else the one `values` holds of
/// it knowable at `cutoff_ns` —, one `no_trade` states is a session without a
/// trade, any other is missing.
pub fn window_from_store(
    bars: &BarStore,
    values: &DailyValueBook,
    instrument: &str,
    market: MarketId,
    sessions: &[NaiveDate],
    cutoff_ns: i64,
    no_trade: impl Fn(NaiveDate) -> bool,
) -> Window {
    let mut window = Window::default();
    let (Some(first), Some(last)) = (sessions.first(), sessions.last()) else {
        return window;
    };
    let tz = market_tz(market);
    // A daily bar is its session's by the market-local date of its label
    // (`lake_daily.rs`, "The session, not the label"); the newest held wins.
    let traded: std::collections::BTreeMap<NaiveDate, _> = bars
        .completed(instrument, Timeframe::D1)
        .filter(|completed| completed.provenance.available_at_ns <= cutoff_ns)
        .map(|completed| {
            (
                local_datetime(completed.bar.ts_ns(), tz).date_naive(),
                completed.bar,
            )
        })
        .filter(|(date, _)| first <= date && date <= last)
        .collect();
    for session in sessions {
        let read = match traded.get(session) {
            Some(bar) => {
                let bar = **bar;
                match values.value(market, instrument, *session, cutoff_ns) {
                    None => WindowSession::Traded(bar),
                    Some(value) => {
                        if let Some(with_value) = filled(&bar, &value) {
                            window.side_valued.push((*session, value));
                            WindowSession::Traded(with_value)
                        } else {
                            if let Some(own) = bar_value(&bar) {
                                window.compared.push(Comparison {
                                    instrument: instrument.to_owned(),
                                    session: *session,
                                    bar: own,
                                    book: value.amount(),
                                });
                            }
                            WindowSession::Traded(bar)
                        }
                    }
                }
            }
            None if no_trade(*session) => WindowSession::NoTrade,
            None => WindowSession::Missing,
        };
        window.sessions.push(read);
    }
    window
}

/// `instrument`'s market cap, USD, as of `session`, knowable at `cutoff_ns`,
/// with the date the source stated it for: the NASDAQ screener's snapshot
/// (`derive_reference.rs`, the US source).
pub fn us_cap(
    refs: &ReferenceBook,
    instrument: &str,
    session: NaiveDate,
    cutoff_ns: i64,
) -> Option<(f64, NaiveDate)> {
    refs.latest_on_or_before(
        ReferenceSource::NasdaqScreener,
        instrument,
        session,
        cutoff_ns,
    )
    .and_then(|fact| fact.market_cap.map(|cap| (cap, fact.as_of)))
}

/// The floors' reading of `instrument` for a detection on the daily bar of
/// `session`, decided at `cutoff_ns`: the mean over the sessions of a known
/// official value when [`US_GATE_ADV_MIN_SESSIONS`] are (module doc).
pub fn judge(
    bars: &BarStore,
    refs: &ReferenceBook,
    values: &DailyValueBook,
    calendar: &dyn MarketCalendar,
    instrument: &str,
    session: NaiveDate,
    cutoff_ns: i64,
) -> UsReading {
    let window = session_window(calendar, session, US_ADV_SESSIONS)
        .map(|sessions| {
            window_from_store(
                bars,
                values,
                instrument,
                MarketId::Us,
                &sessions,
                cutoff_ns,
                |_| false,
            )
            .sessions
        })
        .unwrap_or_default();
    let cap = us_cap(refs, instrument, session, cutoff_ns).map(|(cap, _)| cap);
    us_floors_min(&window, cap, US_GATE_ADV_MIN_SESSIONS)
}

/// The exclusion code of a reading (`universe_gate::UniverseExclusion`'s
/// vocabulary); `None` = a member, kept.
pub const fn exclusion_code(verdict: UsVerdict) -> Option<&'static str> {
    match verdict {
        UsVerdict::Member => None,
        UsVerdict::BelowCap => Some("BELOW_MARKET_CAP"),
        UsVerdict::BelowAdv => Some("BELOW_LIQUIDITY"),
        UsVerdict::NotReady => Some("NOT_READY"),
        // The listing half is the deployment's; a caller that judged it says
        // so in the rule's own words.
        UsVerdict::UnsupportedExchange | UsVerdict::NotCommon => Some(verdict.code()),
    }
}

/// What was read, for the exclusion's detail, with the sessions the average is
/// the mean of — `TURNOVER_MEAN_N:<n>` when it was judged,
/// `TURNOVER_HISTORY_SHORT:<n>` when too few were known (the KR gate's markers).
pub fn detail(reading: &UsReading, session: NaiveDate) -> String {
    let known =
        |value: Option<f64>| value.map_or_else(|| "unknown".to_owned(), |v| format!("{v:.0}"));
    let n = reading.known_sessions();
    let text = match reading.verdict {
        UsVerdict::BelowCap => format!(
            "MARKET_CAP {} < {US_MIN_MARKET_CAP_USD:.0} USD on {session}",
            known(reading.market_cap_usd)
        ),
        UsVerdict::BelowAdv => format!(
            "ADV{n} {} < {US_MIN_ADV_USD:.0} USD over the sessions ending {session} \
             (no-trade sessions {}) · TURNOVER_MEAN_N:{n}",
            known(reading.adv_usd),
            reading.no_trade_sessions
        ),
        _ => format!(
            "{} ({session}; MARKET_CAP {}, ADV{US_ADV_SESSIONS} {})",
            reading.why.as_deref().unwrap_or(reading.verdict.code()),
            known(reading.market_cap_usd),
            known(reading.adv_usd)
        ),
    };
    if reading.verdict == UsVerdict::NotReady && reading.adv_usd.is_none() {
        format!(
            "TURNOVER_HISTORY_SHORT:{n} — {US_ADV_SESSIONS}세션 중 공식 거래대금 {n}세션 \
             (판정 하한 {US_GATE_ADV_MIN_SESSIONS}) · {text}"
        )
    } else {
        text
    }
}
