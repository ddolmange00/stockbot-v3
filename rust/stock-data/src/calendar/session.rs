//! Session boundary tables — the only place a wall-clock time is written down.
//!
//! The Python originals (`stockbot/markets/kr/calendar/market_session.py`,
//! `stockbot/markets/us/calendar/us_session.py`) already treat their session
//! times as a published SSOT precisely because the audit of 2026-06-10 found the
//! same boundary spelled out in seven modules. This port keeps that rule
//! structurally: every boundary is one named [`LocalMinute`] constant, each
//! market's [`SessionSchedule`] is assembled from those constants, and phase
//! classification is a table walk. No kernel outside this file writes `09:00`.
//!
//! The functions here are pure in the strongest sense: they take a *local*
//! wall-clock minute and the caller's trading-day verdict. They never read a
//! clock, never consult a holiday list, and never convert a time zone — that
//! wiring lives in [`super::us_rules`] / [`super::trading_days`], which own the
//! calendar facts, exactly as `us_market_clock.py` is the glue for the Python
//! kernel.

use chrono::{DateTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use stock_domain::market::MarketId;

use crate::error::KernelError;

/// Minutes elapsed since local midnight (`0..=1439`).
///
/// Session boundaries are *wall-clock* facts: "the regular session opens 09:30
/// ET" holds in both EST and EDT. Carrying the boundary as a local minute and
/// converting the instant once (see [`local_minute`]) is what makes DST a data
/// property of the zone rather than a branch in the kernel.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LocalMinute(u16);

/// Boundary constructor for the tables below. Only ever called with the literals
/// written in this file, which is why it can be `const`.
const fn lm(hour: u8, minute: u8) -> LocalMinute {
    LocalMinute(hour as u16 * 60 + minute as u16)
}

impl LocalMinute {
    /// Minutes in a civil day; the ceiling of the half-open session window.
    pub const MINUTES_PER_DAY: u16 = 24 * 60;

    /// Builds a local minute, refusing anything outside `00:00..=23:59`.
    ///
    /// Out-of-range input is an error, never a clamp: a clamped boundary would
    /// silently reclassify a session.
    pub fn new(hour: u8, minute: u8) -> Result<LocalMinute, KernelError> {
        if hour >= 24 {
            return Err(KernelError::InvalidParameter {
                name: "hour",
                reason: format!("must be 0..=23, got {hour}"),
            });
        }
        if minute >= 60 {
            return Err(KernelError::InvalidParameter {
                name: "minute",
                reason: format!("must be 0..=59, got {minute}"),
            });
        }
        Ok(lm(hour, minute))
    }

    /// Hour of the local day.
    pub const fn hour(self) -> u8 {
        (self.0 / 60) as u8
    }

    /// Minute within [`LocalMinute::hour`].
    pub const fn minute(self) -> u8 {
        (self.0 % 60) as u8
    }

    /// Minutes since local midnight.
    pub const fn minutes_since_midnight(self) -> u16 {
        self.0
    }
}

/// Converts a UTC instant to the zone's civil date-time.
///
/// `chrono` resolves the UTC offset from the IANA table per instant, which is
/// the same thing Python's `zoneinfo` does in `_to_kst` / `_to_et`; neither the
/// table nor this function knows what DST is.
pub fn local_datetime(at_utc_ns: i64, tz: Tz) -> DateTime<Tz> {
    tz.from_utc_datetime(&DateTime::<Utc>::from_timestamp_nanos(at_utc_ns).naive_utc())
}

/// The local wall-clock minute of `at_utc_ns` in `tz`.
///
/// Seconds are truncated, matching the Python comparison `time() >= boundary`
/// on minute-aligned boundaries: 09:00:30 is inside the 09:00 phase either way.
pub fn local_minute(at_utc_ns: i64, tz: Tz) -> LocalMinute {
    let local = local_datetime(at_utc_ns, tz);
    LocalMinute((local.hour() * 60 + local.minute()) as u16)
}

/// Exchange time zone for a market. The one place either zone is named.
pub const fn market_tz(market: MarketId) -> Tz {
    match market {
        MarketId::Kr => chrono_tz::Asia::Seoul,
        MarketId::Us => chrono_tz::America::New_York,
    }
}

// ── KR boundaries (KST) — `market_session.py:47-53` ─────────────────────────

/// 08:00 NXT pre-market opens.
pub const KR_NXT_PRE_OPEN: LocalMinute = lm(8, 0);
/// 08:50 NXT pre closes / KRX call-auction tail.
pub const KR_PRE_AUCTION: LocalMinute = lm(8, 50);
/// 09:00 continuous matching opens (NXT main follows 30s later; a scan phase,
/// not an order gate, so the 30s is immaterial — `market_session.py:11-13`).
pub const KR_CONTINUOUS_OPEN: LocalMinute = lm(9, 0);
/// 15:20 KRX continuous matching ends.
pub const KR_CONTINUOUS_CLOSE: LocalMinute = lm(15, 20);
/// 15:30 closing auction done → today's KRX daily bar is final.
pub const KR_SESSION_COMPLETE: LocalMinute = lm(15, 30);
/// 15:40 NXT after-market opens.
pub const KR_NXT_AFTER_OPEN: LocalMinute = lm(15, 40);
/// 20:00 NXT after-market closes — and, since 2026-09-14, the KRX after-market
/// (16:00-20:00 continuous matching; KRX press release 2026-09-09 "주식시장
/// 애프터마켓 개설(9.14)", noti_no 260915744 — it replaced the 16:00-18:00
/// single-price after-hours market). Both are [`KrSessionPhase::NxtAfter`].
pub const KR_NXT_AFTER_CLOSE: LocalMinute = lm(20, 0);

/// 15:40 — end of the manage/liquidate observation window.
///
/// Deliberately its own literal and **not** an alias of [`KR_NXT_AFTER_OPEN`]:
/// `market_session.py:61-67` records that the equal value is a boundary
/// coincidence, not a shared meaning (prints do continue after 15:40; the gate
/// exists because this system trades the regular session only). Introducing
/// after-hours trading must move one constant without dragging the other.
pub const KR_MANAGE_SESSION_END: LocalMinute = lm(15, 40);

/// 09:00 — start of the morning sector-priming window (= [`KR_CONTINUOUS_OPEN`]
/// by construction; the window opens with continuous matching).
pub const KR_MORNING_PRIME_START: LocalMinute = KR_CONTINUOUS_OPEN;
/// 09:30 — end of the morning sector-priming window.
pub const KR_MORNING_PRIME_END: LocalMinute = lm(9, 30);
/// 11:30 — start of the lunch momentum-fade soft-suppression window.
pub const KR_LUNCH_SUPPRESS_START: LocalMinute = lm(11, 30);
/// 13:00 — end of the lunch momentum-fade soft-suppression window.
pub const KR_LUNCH_SUPPRESS_END: LocalMinute = lm(13, 0);

// ── US boundaries (ET) — `us_session.py:36-40` ──────────────────────────────

/// 04:00 pre-market opens.
pub const US_PRE_OPEN: LocalMinute = lm(4, 0);
/// 09:30 regular session opens.
pub const US_REGULAR_OPEN: LocalMinute = lm(9, 30);
/// 16:00 regular session closes → today's daily bar is final.
pub const US_REGULAR_CLOSE: LocalMinute = lm(16, 0);
/// 13:00 regular close on early-close days.
pub const US_EARLY_CLOSE: LocalMinute = lm(13, 0);
/// 20:00 after-market closes.
pub const US_AFTER_CLOSE: LocalMinute = lm(20, 0);

// ── phases ─────────────────────────────────────────────────────────────────

/// Coarse session state shared by every market (`IMP-20-KERNEL.md` §7).
///
/// `Halted` is intentionally unreachable from a calendar: a halt is an exchange
/// event, not a time of day. [`super::MarketCalendar`] never returns it, and a
/// caller that tracks halts overrides the state from its own flag.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionState {
    /// Before the opening auction; pre/after-hours venues may be live.
    PreOpen,
    /// Single-price opening auction.
    OpenAuction,
    /// Continuous matching.
    Regular,
    /// Single-price closing auction.
    CloseAuction,
    /// Post-close extended trading.
    AfterHours,
    /// Outside every session, or not a trading day.
    Closed,
    /// Trading suspended by the exchange. Never produced by a calendar.
    Halted,
}

impl SessionState {
    /// Every variant, in declaration order.
    pub const ALL: [SessionState; 7] = [
        SessionState::PreOpen,
        SessionState::OpenAuction,
        SessionState::Regular,
        SessionState::CloseAuction,
        SessionState::AfterHours,
        SessionState::Closed,
        SessionState::Halted,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            SessionState::PreOpen => "PRE_OPEN",
            SessionState::OpenAuction => "OPEN_AUCTION",
            SessionState::Regular => "REGULAR",
            SessionState::CloseAuction => "CLOSE_AUCTION",
            SessionState::AfterHours => "AFTER_HOURS",
            SessionState::Closed => "CLOSED",
            SessionState::Halted => "HALTED",
        }
    }
}

/// KR phase, at the granularity the Python scanner classifies
/// (`market_session.py:99-107`). Kept alongside [`SessionState`] because the
/// scan-profile routing distinguishes NXT windows from KRX auctions.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KrSessionPhase {
    /// 08:00-08:50 NXT pre-market live.
    NxtPre,
    /// 08:50-09:00 KRX call auction, open imminent.
    PreOpen,
    /// 09:00-15:20 KRX continuous matching.
    Continuous,
    /// 15:20-15:40 KRX closing auction (bar final at 15:30) + NXT single-price.
    Closing,
    /// 15:40-20:00 NXT after-market live; KRX after-market 16:00-20:00 since
    /// 2026-09-14. An extended session ([`SessionState::AfterHours`]), never the
    /// regular one: regular-only resampling and the fill models exclude it.
    NxtAfter,
    /// Outside any session, or not a trading day.
    Closed,
}

impl KrSessionPhase {
    /// Contract string, identical to the Python `SessionPhase` `StrEnum` value.
    pub const fn code(self) -> &'static str {
        match self {
            KrSessionPhase::NxtPre => "nxt_pre",
            KrSessionPhase::PreOpen => "pre_open",
            KrSessionPhase::Continuous => "continuous",
            KrSessionPhase::Closing => "closing",
            KrSessionPhase::NxtAfter => "nxt_after",
            KrSessionPhase::Closed => "closed",
        }
    }

    /// Coarse state this phase maps onto.
    ///
    /// `Closing` covers 15:20-15:40, i.e. the KRX closing auction *and* the NXT
    /// single-price handoff; `CloseAuction` is the honest coarse label for the
    /// whole window because the daily bar is decided inside it.
    pub const fn session_state(self) -> SessionState {
        match self {
            KrSessionPhase::NxtPre => SessionState::PreOpen,
            KrSessionPhase::PreOpen => SessionState::OpenAuction,
            KrSessionPhase::Continuous => SessionState::Regular,
            KrSessionPhase::Closing => SessionState::CloseAuction,
            KrSessionPhase::NxtAfter => SessionState::AfterHours,
            KrSessionPhase::Closed => SessionState::Closed,
        }
    }
}

/// US phase (`us_session.py:43-49`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UsSessionPhase {
    /// 04:00-09:30 ET pre-market.
    Pre,
    /// 09:30-16:00 ET (09:30-13:00 on early-close days).
    Regular,
    /// 16:00-20:00 ET (13:00-20:00 on early-close days).
    After,
    /// Outside any session, or not a trading day.
    Closed,
}

impl UsSessionPhase {
    /// Contract string, identical to the Python `UsSessionPhase` value.
    pub const fn code(self) -> &'static str {
        match self {
            UsSessionPhase::Pre => "pre",
            UsSessionPhase::Regular => "regular",
            UsSessionPhase::After => "after",
            UsSessionPhase::Closed => "closed",
        }
    }

    /// Coarse state this phase maps onto. The US opening/closing auctions are
    /// not separately classified by the Python kernel, so no `OpenAuction` /
    /// `CloseAuction` is invented here.
    pub const fn session_state(self) -> SessionState {
        match self {
            UsSessionPhase::Pre => SessionState::PreOpen,
            UsSessionPhase::Regular => SessionState::Regular,
            UsSessionPhase::After => SessionState::AfterHours,
            UsSessionPhase::Closed => SessionState::Closed,
        }
    }
}

// ── the table ──────────────────────────────────────────────────────────────

/// One market's session table: ascending boundaries, each naming the phase that
/// is live from it until the next boundary.
///
/// The final row must map to the closed phase, so the window ends where the
/// table ends and no phase leaks past midnight.
#[derive(Copy, Clone, Debug)]
pub struct SessionSchedule<P: 'static> {
    /// Which market this table describes.
    pub market: MarketId,
    /// Exchange time zone the boundaries are wall-clock times in.
    pub tz: Tz,
    /// `(boundary, phase live from that boundary)`, strictly ascending.
    pub phases: &'static [(LocalMinute, P)],
    /// Phase before the first boundary and after the last.
    pub closed: P,
    /// Local minute from which today's daily bar is final.
    pub session_complete: LocalMinute,
}

impl<P: Copy> SessionSchedule<P> {
    /// Phase at `local` given the caller's trading-day verdict.
    ///
    /// Half-open windows `[start, next)`, exactly as the Python chain of
    /// `start <= t < end` comparisons. A non-trading day short-circuits to
    /// [`SessionSchedule::closed`] before any boundary is read.
    pub fn phase_at(&self, local: LocalMinute, is_trading_day: bool) -> P {
        if !is_trading_day {
            return self.closed;
        }
        let mut phase = self.closed;
        for (boundary, candidate) in self.phases {
            if local < *boundary {
                break;
            }
            phase = *candidate;
        }
        phase
    }

    /// Has the session that finalizes the daily bar already closed at `local`?
    pub fn is_session_complete(&self, local: LocalMinute) -> bool {
        local >= self.session_complete
    }
}

/// KR table. 15:30 (`session_complete`) is a *bar-finality* boundary, not a
/// phase boundary — `Closing` spans 15:20-15:40 — so it appears only here.
pub const KR_SCHEDULE: SessionSchedule<KrSessionPhase> = SessionSchedule {
    market: MarketId::Kr,
    tz: chrono_tz::Asia::Seoul,
    phases: &[
        (KR_NXT_PRE_OPEN, KrSessionPhase::NxtPre),
        (KR_PRE_AUCTION, KrSessionPhase::PreOpen),
        (KR_CONTINUOUS_OPEN, KrSessionPhase::Continuous),
        (KR_CONTINUOUS_CLOSE, KrSessionPhase::Closing),
        (KR_NXT_AFTER_OPEN, KrSessionPhase::NxtAfter),
        (KR_NXT_AFTER_CLOSE, KrSessionPhase::Closed),
    ],
    closed: KrSessionPhase::Closed,
    session_complete: KR_SESSION_COMPLETE,
};

/// US table for a full session.
pub const US_SCHEDULE: SessionSchedule<UsSessionPhase> = SessionSchedule {
    market: MarketId::Us,
    tz: chrono_tz::America::New_York,
    phases: &[
        (US_PRE_OPEN, UsSessionPhase::Pre),
        (US_REGULAR_OPEN, UsSessionPhase::Regular),
        (US_REGULAR_CLOSE, UsSessionPhase::After),
        (US_AFTER_CLOSE, UsSessionPhase::Closed),
    ],
    closed: UsSessionPhase::Closed,
    session_complete: US_REGULAR_CLOSE,
};

/// US table for an early-close day: one row moves, nothing else does.
pub const US_EARLY_CLOSE_SCHEDULE: SessionSchedule<UsSessionPhase> = SessionSchedule {
    market: MarketId::Us,
    tz: chrono_tz::America::New_York,
    phases: &[
        (US_PRE_OPEN, UsSessionPhase::Pre),
        (US_REGULAR_OPEN, UsSessionPhase::Regular),
        (US_EARLY_CLOSE, UsSessionPhase::After),
        (US_AFTER_CLOSE, UsSessionPhase::Closed),
    ],
    closed: UsSessionPhase::Closed,
    session_complete: US_EARLY_CLOSE,
};

/// Picks the US table for the day.
pub const fn us_schedule(early_close: bool) -> SessionSchedule<UsSessionPhase> {
    if early_close {
        US_EARLY_CLOSE_SCHEDULE
    } else {
        US_SCHEDULE
    }
}

/// KR phase at a local KST minute (`market_session.session_phase`).
pub fn kr_session_phase(local: LocalMinute, is_trading_day: bool) -> KrSessionPhase {
    KR_SCHEDULE.phase_at(local, is_trading_day)
}

/// US phase at a local ET minute (`us_session.us_session_phase`).
pub fn us_session_phase(
    local: LocalMinute,
    is_trading_day: bool,
    early_close: bool,
) -> UsSessionPhase {
    us_schedule(early_close).phase_at(local, is_trading_day)
}

/// Coarse [`SessionState`] for either market, routed through the market's own
/// phase enum so the two ports cannot drift apart.
pub fn session_state_at(
    market: MarketId,
    local: LocalMinute,
    is_trading_day: bool,
    early_close: bool,
) -> SessionState {
    match market {
        MarketId::Kr => kr_session_phase(local, is_trading_day).session_state(),
        MarketId::Us => us_session_phase(local, is_trading_day, early_close).session_state(),
    }
}

/// Local minute from which `market`'s daily bar is final on that day.
pub const fn session_complete_minute(market: MarketId, early_close: bool) -> LocalMinute {
    match market {
        MarketId::Kr => KR_SCHEDULE.session_complete,
        MarketId::Us => us_schedule(early_close).session_complete,
    }
}

/// A dated session table, supplied as calendar data for special exchange hours.
/// Equal boundaries represent absent phases (the US has no separate auction window).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionHours {
    pub pre_open: LocalMinute,
    pub open_auction: LocalMinute,
    pub regular_open: LocalMinute,
    pub close_auction: LocalMinute,
    pub after_hours: LocalMinute,
    pub closed: LocalMinute,
    pub session_complete: LocalMinute,
}

impl SessionHours {
    /// Existing canonical schedules, unchanged when no dated override is supplied.
    pub const fn standard(market: MarketId, early_close: bool) -> Self {
        match market {
            MarketId::Kr => Self {
                pre_open: KR_NXT_PRE_OPEN,
                open_auction: KR_PRE_AUCTION,
                regular_open: KR_CONTINUOUS_OPEN,
                close_auction: KR_CONTINUOUS_CLOSE,
                after_hours: KR_NXT_AFTER_OPEN,
                closed: KR_NXT_AFTER_CLOSE,
                session_complete: KR_SESSION_COMPLETE,
            },
            MarketId::Us => {
                let close = session_complete_minute(market, early_close);
                Self {
                    pre_open: US_PRE_OPEN,
                    open_auction: US_REGULAR_OPEN,
                    regular_open: US_REGULAR_OPEN,
                    close_auction: close,
                    after_hours: close,
                    closed: US_AFTER_CLOSE,
                    session_complete: close,
                }
            }
        }
    }

    /// Refuse malformed serialized minutes and incoherent phase/finality boundaries.
    pub fn validate(self) -> Result<(), KernelError> {
        let phases = [
            self.pre_open,
            self.open_auction,
            self.regular_open,
            self.close_auction,
            self.after_hours,
            self.closed,
        ];
        if phases
            .iter()
            .chain([&self.session_complete])
            .any(|minute| minute.minutes_since_midnight() >= LocalMinute::MINUTES_PER_DAY)
            || phases.windows(2).any(|pair| pair[0] > pair[1])
            || self.regular_open >= self.close_auction
            || self.close_auction > self.session_complete
            || self.session_complete > self.after_hours
        {
            return Err(KernelError::InvalidParameter {
                name: "session_hours",
                reason: "invalid minute, phase order or session finality".into(),
            });
        }
        Ok(())
    }

    /// Same half-open phase table as the standard schedules, with dated boundaries.
    pub fn state_at(self, local: LocalMinute) -> SessionState {
        let mut state = SessionState::Closed;
        for (boundary, next) in [
            (self.pre_open, SessionState::PreOpen),
            (self.open_auction, SessionState::OpenAuction),
            (self.regular_open, SessionState::Regular),
            (self.close_auction, SessionState::CloseAuction),
            (self.after_hours, SessionState::AfterHours),
            (self.closed, SessionState::Closed),
        ] {
            if local < boundary {
                break;
            }
            state = next;
        }
        state
    }
}

/// Is `local` inside the half-open window `[start, end)`?
///
/// Port of `market_session.is_in_kr_window`, generalised to any market's local
/// minute because the rule (`start <= t < end`, empty when `start >= end`) has
/// nothing KR-specific in it. Consumers of the lunch-suppression and
/// morning-prime windows call this instead of re-deriving the comparison.
pub fn is_in_local_window(local: LocalMinute, start: LocalMinute, end: LocalMinute) -> bool {
    if start >= end {
        return false;
    }
    start <= local && local < end
}
