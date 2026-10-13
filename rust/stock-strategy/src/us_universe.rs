//! `STRATEGY.md` §2 US universe — pure, no clock and no I/O (the owner's
//! decision 2026-10-05, replacing the 135-symbol legacy list): a US instrument
//! belongs to the universe when its market cap is at least 3억 USD, its
//! 20-session average traded value is at least 1,000만 USD, and it is a common
//! stock listed where KIS can address it (NASDAQ · NYSE · AMEX).
//!
//! One definition, two readers: the monthly producer that writes the universe
//! file (`stock-host` bin `us-universe`, every candidate's [`UsReading`] in its
//! evidence — [`us_universe`]: the listing, then the floors) and the runner's
//! discovery gate (`stock-host` `composition/us_universe_gate.rs`, the floors at
//! the detection's session — [`us_floors`]: an instrument the runner holds was
//! admitted by its deployment, whose venue check is the listing's and whose
//! universe file was this rule's). Neither re-derives a piece of it.
//!
//! # The traded value
//!
//! The average is over the [`US_ADV_SESSIONS`] sessions ending at the as-of
//! session — **sessions, not bars**: a session without a bar is not skipped
//! (skipping it would average the bars around a halt into a larger figure).
//! Each session's value is the consolidated daily bar's **official** traded
//! value as [`average_daily_turnover`] reads it off the bar's price grid
//! (lead decision 2026-10-05, the ADV basis of the §6 participation cap); a
//! session the source stated without a trade counts 0 — a no-trade
//! statement, or a bar of no volume and no traded value (the daily collector
//! writes one for a listed name that did not trade: nothing traded is an
//! official 0, not a missing figure). A session with a bar of a trade but no
//! official traded value (`close × volume` would be a proxy), or with neither
//! a bar nor a no-trade statement, leaves the average **not ready** — never
//! 0, never a pass.
//!
//! That is the monthly producer's reading ([`us_floors`], every one of the
//! [`US_ADV_SESSIONS`] known). The runner's gate reads the KR gate's rule
//! instead (owner decision 2026-10-13 05:0x, both markets; lead 46 — a new
//! listing is often a mover): [`us_floors_min`] with
//! [`US_GATE_ADV_MIN_SESSIONS`] — the sessions of a known official value (a
//! no-trade session's 0 included) are the `n` the average is the mean of; a
//! session without a bar or without an official value is not one of them and
//! not 0; `n` below the minimum is not ready ([`UsReading::known_sessions`]).
//! Until the producer reads it too, a listing younger than the window is not
//! in the universe file the runner holds.
//!
//! # The verdict
//!
//! An instrument's [`UsReading`] carries every figure that could be read and
//! one [`UsVerdict`]: a listing the rule does not admit first (venue, then
//! common stock), then a floor that fails on a known figure (market cap, then
//! traded value), then an input not known, then membership. A known failure
//! outranks an unknown, so an instrument is never reported "not ready" while
//! a floor it is known to fail would exclude it anyway.

use chrono::NaiveDate;
use serde::Serialize;
use stock_data::bar::Bar;
use stock_data::calendar::MarketCalendar;
use stock_data::quant::risk_sizer::{AdvBasis, average_daily_turnover};

/// `US_SCAN_MIN_MARKET_CAP_USD`: 3억 USD (`STRATEGY.md` §2 US).
pub const US_MIN_MARKET_CAP_USD: f64 = 300_000_000.0;
/// `US_SCAN_MIN_ADV_USD`: 1,000만 USD (`STRATEGY.md` §2 US).
pub const US_MIN_ADV_USD: f64 = 10_000_000.0;
/// Sessions the average traded value is taken over.
pub const US_ADV_SESSIONS: usize = 20;
/// The fewest sessions of a known official value the runner's gate judges the
/// mean of (owner decision 2026-10-13 05:0x, KR's
/// `universe::GATE_TURNOVER_MIN_SESSIONS`): fewer is not ready.
pub const US_GATE_ADV_MIN_SESSIONS: usize = 5;
/// The rule's name, carried by every file and reading made under it.
pub const US_UNIVERSE_RULE: &str = "us_liquidity_floor.v1";
/// The KIS overseas exchange codes an instrument must carry (`EXCD`).
pub const US_KIS_EXCD: [&str; 3] = ["NAS", "NYS", "AMS"];

/// One session of the window, as the source stated it.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowSession {
    /// A completed daily bar.
    Traded(Bar),
    /// The source collected the session and the instrument did not trade.
    NoTrade,
    /// Neither a bar nor a no-trade statement.
    Missing,
}

/// What an instrument's listing says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsListing<'a> {
    /// A common stock by the listing master's rule
    /// (`common_stock_name_markers`).
    pub common_stock: bool,
    /// Its KIS exchange code, when its venue has one.
    pub kis_excd: Option<&'a str>,
}

/// The rule's verdict on one instrument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsVerdict {
    /// Every floor passes.
    Member,
    /// Listed where KIS cannot address it.
    UnsupportedExchange,
    /// Not a common stock.
    NotCommon,
    /// Its market cap is below [`US_MIN_MARKET_CAP_USD`].
    BelowCap,
    /// Its average traded value is below [`US_MIN_ADV_USD`].
    BelowAdv,
    /// An input is not known: not judged, never a pass.
    NotReady,
}

impl UsVerdict {
    /// The code a file, an evidence row or an exclusion names.
    pub const fn code(self) -> &'static str {
        match self {
            UsVerdict::Member => "MEMBER",
            UsVerdict::UnsupportedExchange => "UNSUPPORTED_EXCHANGE",
            UsVerdict::NotCommon => "NOT_COMMON",
            UsVerdict::BelowCap => "BELOW_CAP",
            UsVerdict::BelowAdv => "BELOW_ADV",
            UsVerdict::NotReady => "NOT_READY",
        }
    }
}

/// The rule's reading of one instrument: the verdict and every figure behind
/// it that could be read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UsReading {
    pub verdict: UsVerdict,
    /// The average official traded value, USD; `None` when it is not ready.
    pub adv_usd: Option<f64>,
    /// Sessions of the window with a bar of a trade.
    pub traded_sessions: usize,
    /// Sessions the source stated without a trade — a no-trade statement or a
    /// bar of no volume (counted as 0).
    pub no_trade_sessions: usize,
    /// Sessions with a bar but no official traded value.
    pub unofficial_sessions: usize,
    /// Sessions with neither a bar nor a no-trade statement — and, when the
    /// window itself is short, the sessions it lacks.
    pub missing_sessions: usize,
    /// The market cap, USD, when known.
    pub market_cap_usd: Option<f64>,
    /// What is not known, when the verdict is [`UsVerdict::NotReady`].
    pub why: Option<String>,
}

impl UsReading {
    /// The sessions of a known official value — a bar of a trade with one, and
    /// a no-trade session (0): the `n` the average is the mean of.
    pub const fn known_sessions(&self) -> usize {
        self.traded_sessions - self.unofficial_sessions + self.no_trade_sessions
    }
}

/// The `n` sessions ending at `last` (`last` included when it is a session),
/// oldest first; `None` when the calendar cannot say whether a day in reach is
/// open — a window the calendar cannot place is not guessed.
pub fn session_window(
    calendar: &dyn MarketCalendar,
    last: NaiveDate,
    n: usize,
) -> Option<Vec<NaiveDate>> {
    let mut days = Vec::with_capacity(n);
    let mut day = last;
    // Ten calendar days for each session is far beyond any exchange's run of
    // closures; a walk that exhausts it is a calendar that has stopped.
    for _ in 0..n.saturating_mul(10).max(10) {
        if days.len() == n {
            break;
        }
        if calendar.is_open_day(day)? {
            days.push(day);
        }
        day = day.pred_opt()?;
    }
    (days.len() == n).then(|| {
        days.reverse();
        days
    })
}

/// The §2 US reading of one instrument: its listing ([`UsListing`]), then the
/// floors ([`us_floors`]) — a listing the rule does not admit outranks them.
pub fn us_universe(
    window: &[WindowSession],
    market_cap_usd: Option<f64>,
    listing: UsListing<'_>,
) -> UsReading {
    let mut reading = us_floors(window, market_cap_usd);
    let listed = if !listing
        .kis_excd
        .is_some_and(|code| US_KIS_EXCD.contains(&code))
    {
        Some(UsVerdict::UnsupportedExchange)
    } else if !listing.common_stock {
        Some(UsVerdict::NotCommon)
    } else {
        None
    };
    if let Some(verdict) = listed {
        reading.verdict = verdict;
        reading.why = None;
    }
    reading
}

/// The §2 US floors of one instrument as the monthly producer reads them:
/// `window` is the [`US_ADV_SESSIONS`] sessions ending at the as-of session
/// ([`session_window`]), oldest first, every one of them known;
/// `market_cap_usd` its market cap as of that session when known.
pub fn us_floors(window: &[WindowSession], market_cap_usd: Option<f64>) -> UsReading {
    us_floors_min(window, market_cap_usd, US_ADV_SESSIONS)
}

/// [`us_floors`] judging the mean over the sessions of a known official value
/// when at least `min_known` of the window are (module doc, "The traded
/// value"; the runner's gate passes [`US_GATE_ADV_MIN_SESSIONS`]); at
/// [`US_ADV_SESSIONS`] it is [`us_floors`].
pub fn us_floors_min(
    window: &[WindowSession],
    market_cap_usd: Option<f64>,
    min_known: usize,
) -> UsReading {
    let mut reading = UsReading {
        verdict: UsVerdict::NotReady,
        adv_usd: None,
        traded_sessions: 0,
        no_trade_sessions: 0,
        unofficial_sessions: 0,
        missing_sessions: US_ADV_SESSIONS.saturating_sub(window.len()),
        market_cap_usd: market_cap_usd.filter(|cap| cap.is_finite() && *cap >= 0.0),
        why: None,
    };
    let mut total = 0.0_f64;
    for session in window {
        match session {
            // Nothing traded: the official value is 0.
            WindowSession::Traded(bar)
                if bar.volume() == 0 && bar.turnover().is_none_or(|value| value == 0) =>
            {
                reading.no_trade_sessions += 1;
            }
            WindowSession::Traded(bar) => {
                reading.traded_sessions += 1;
                // One bar through the runner's own ADV reading: its official
                // traded value off the bar's price grid, or a proxy.
                let one = average_daily_turnover(std::slice::from_ref(bar), 1);
                match (one.basis(), one.value()) {
                    (AdvBasis::Official, Some(value)) => total += value,
                    _ => reading.unofficial_sessions += 1,
                }
            }
            WindowSession::NoTrade => reading.no_trade_sessions += 1,
            WindowSession::Missing => reading.missing_sessions += 1,
        }
    }
    // At `min_known` = the window, every session known: no session missing, none unofficial.
    let known = reading.known_sessions();
    let adv_ready = window.len() <= US_ADV_SESSIONS && known >= min_known.max(1);
    if adv_ready {
        let average = total / known as f64;
        reading.adv_usd = average.is_finite().then_some(average);
    }

    reading.verdict = if reading
        .market_cap_usd
        .is_some_and(|cap| cap < US_MIN_MARKET_CAP_USD)
    {
        UsVerdict::BelowCap
    } else if reading.adv_usd.is_some_and(|adv| adv < US_MIN_ADV_USD) {
        UsVerdict::BelowAdv
    } else if reading.market_cap_usd.is_none() || reading.adv_usd.is_none() {
        let mut unknown = Vec::new();
        if reading.market_cap_usd.is_none() {
            unknown.push("시총 미상".to_owned());
        }
        if reading.adv_usd.is_none() {
            unknown.push(format!(
                "{US_ADV_SESSIONS}세션 평균 공식 거래대금 미상 — 봉·무체결 표지 없는 세션 {}, \
                 공식 거래대금 없는 세션 {}",
                reading.missing_sessions, reading.unofficial_sessions
            ));
        }
        reading.why = Some(unknown.join(" · "));
        UsVerdict::NotReady
    } else {
        UsVerdict::Member
    };
    reading
}
