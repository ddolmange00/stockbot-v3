//! Event windows — pure port of `stockbot/market_data/event_windows.py`.
//!
//! One question: *at this decision instant, which scheduled-event windows are
//! active?* Two sources of window, exactly as in the Python original:
//!
//! * **ledger-derived** ([`WindowSource::Ledger`]) — US official releases
//!   (FOMC/CPI/CORE_CPI/NFP/PPI/PCE/GDP) and KR releases
//!   (CPI/EMPLOYMENT/INDUSTRIAL_ACTIVITY). This kernel reads only
//!   `kind`/`country`/`scheduled_at_utc`/`event_id` off a collected row;
//!   the row vocabulary is owned by the collectors.
//! * **rule-derived** ([`WindowSource::Rule`] / [`WindowSource::Announced`]) —
//!   KR-only schedules with no ledger: monthly option expiry (second Thursday),
//!   quadruple witching (Mar/Jun/Sep/Dec), the MSCI quarterly review effective
//!   session, and the statutory-filing earnings season. The open-day verdict is
//!   **injected** ([`TradingDayVerdict`]); this kernel owns no calendar.
//!
//! **Not a gate.** The output is an observation tag (weight 0) and a per-entry
//! `would_block` record. Promotion to a blocking gate happens only after the
//! net-R difference inside vs outside a window has been *measured*.
//!
//! **Window widths are UNMEASURED_PRIOR.** Every minute count in
//! [`window_spec`] and every session boundary below is a literature-informed
//! prior that this repository has never measured; they are constants in this
//! table rather than env knobs so that calibration means editing this table
//! with a measurement in hand.
//!
//! **Boundary contract: both ends inclusive** (`starts_at <= now <= ends_at`),
//! stated here and pinned by `tests/golden_event_windows.rs`.
//!
//! Session boundaries are **not** re-declared here: [`KR_CONTINUOUS_OPEN`] and
//! [`KR_SESSION_COMPLETE`] come from [`crate::calendar::session`], the single
//! place in this crate where a wall-clock time is written down. The two
//! boundaries this module *does* own (the 14:50 auction-tail start and the
//! 10:00 overnight-carry end) exist nowhere else and are built through
//! [`LocalMinute::new`], hence the fallible accessors.
//!
//! Differences from the Python original are listed in the crate-level S8 B
//! report; the behavioural ones are:
//!
//! * `market` is a typed [`MarketId`], so Python's `UNKNOWN_MARKET` unresolved
//!   reason is replaced by a parse failure at the caller's boundary
//!   (`MarketId::from_code`) — a market axis cannot reach this kernel unparsed.
//! * the scheduled instant arrives as `Option<i64>` UTC nanoseconds instead of
//!   an ISO-8601 string: `None` is exactly Python's "`_parse_instant` returned
//!   `None`" and feeds the same `LEDGER_ROW_UNUSABLE` counter, so the string
//!   grammar (naive → refuse, `Z` → `+00:00`) stays an adapter's duty.

use chrono::{Datelike, Days, NaiveDate, TimeZone};
use chrono_tz::Tz;
use stock_domain::market::MarketId;

use crate::calendar::TradingDayVerdict;
use crate::calendar::session::{
    KR_CONTINUOUS_OPEN, KR_SESSION_COMPLETE, LocalMinute, local_datetime, market_tz,
};
use crate::error::KernelError;

// ── vocabulary ──────────────────────────────────────────────────────────────

/// Ledger `kind` values tracked for the US.
pub const LEDGER_KINDS_US: [&str; 7] = ["FOMC", "CPI", "CORE_CPI", "NFP", "PPI", "PCE", "GDP"];
/// Ledger `kind` values tracked for KR.
pub const LEDGER_KINDS_KR: [&str; 3] = ["CPI", "EMPLOYMENT", "INDUSTRIAL_ACTIVITY"];

/// Prefix of every observation tag this module emits.
pub const TAG_PREFIX: &str = "EVENT_WINDOW_";

/// Canonical event vocabulary.
///
/// The country prefix is load-bearing: the ledger uses the same `kind` string
/// for a US and a KR release, and merging `US_CPI` with `KR_CPI` would put two
/// different treatments in one measurement cohort.
///
/// Declaration order matches the Python `EVENT_KINDS` tuple. Sorting is done on
/// [`EventKind::code`], never on this order, because the Python original sorts
/// the *strings* (see [`EventWindowScan::event_kinds`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EventKind {
    /// FOMC decision (14:00 ET) plus the chair's press conference.
    UsFomc,
    /// US CPI.
    UsCpi,
    /// US core CPI.
    UsCoreCpi,
    /// US non-farm payrolls.
    UsNfp,
    /// US PPI.
    UsPpi,
    /// US PCE.
    UsPce,
    /// US GDP.
    UsGdp,
    /// KR CPI.
    KrCpi,
    /// KR employment.
    KrEmployment,
    /// KR industrial activity.
    KrIndustrialActivity,
    /// KR monthly option expiry (second Thursday, or the prior open day).
    KrOptionExpiry,
    /// KR quadruple witching (option expiry in Mar/Jun/Sep/Dec).
    KrQuadWitching,
    /// KR MSCI quarterly review effective session.
    KrMsciRebalance,
    /// KR statutory-filing earnings season.
    KrEarningsSeason,
}

impl EventKind {
    /// Every variant, in the Python `EVENT_KINDS` order.
    pub const ALL: [EventKind; 14] = [
        EventKind::UsFomc,
        EventKind::UsCpi,
        EventKind::UsCoreCpi,
        EventKind::UsNfp,
        EventKind::UsPpi,
        EventKind::UsPce,
        EventKind::UsGdp,
        EventKind::KrCpi,
        EventKind::KrEmployment,
        EventKind::KrIndustrialActivity,
        EventKind::KrOptionExpiry,
        EventKind::KrQuadWitching,
        EventKind::KrMsciRebalance,
        EventKind::KrEarningsSeason,
    ];

    /// Contract string, byte-identical to the Python `event_kind`.
    pub const fn code(self) -> &'static str {
        match self {
            EventKind::UsFomc => "US_FOMC",
            EventKind::UsCpi => "US_CPI",
            EventKind::UsCoreCpi => "US_CORE_CPI",
            EventKind::UsNfp => "US_NFP",
            EventKind::UsPpi => "US_PPI",
            EventKind::UsPce => "US_PCE",
            EventKind::UsGdp => "US_GDP",
            EventKind::KrCpi => "KR_CPI",
            EventKind::KrEmployment => "KR_EMPLOYMENT",
            EventKind::KrIndustrialActivity => "KR_INDUSTRIAL_ACTIVITY",
            EventKind::KrOptionExpiry => "KR_OPTION_EXPIRY",
            EventKind::KrQuadWitching => "KR_QUAD_WITCHING",
            EventKind::KrMsciRebalance => "KR_MSCI_REBALANCE",
            EventKind::KrEarningsSeason => "KR_EARNINGS_SEASON",
        }
    }

    /// Observation tag (`EVENT_WINDOW_<KIND>`).
    pub fn tag(self) -> String {
        format!("{TAG_PREFIX}{}", self.code())
    }

    /// `<COUNTRY>_<kind>` lookup for a ledger row.
    ///
    /// Returns `None` for a combination outside the vocabulary — a window is
    /// never invented for an untracked release.
    pub fn from_ledger(country: MarketId, kind: &str) -> Option<EventKind> {
        let joined = format!("{}_{}", country.code(), kind);
        EventKind::ALL.into_iter().find(|k| k.code() == joined)
    }
}

/// Which side of the scheduled instant a window covers.
///
/// `Pre`/`Post` are the ledger-derived arms; `Session` is a trading-session
/// span (the KR rule windows, and the KR opening window that digests an
/// overnight US release).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum WindowKind {
    /// `[scheduled - pre_minutes, scheduled]`.
    Pre,
    /// `(scheduled, scheduled + post_minutes]`.
    Post,
    /// A trading-session span.
    Session,
}

impl WindowKind {
    /// Every variant, in declaration order.
    pub const ALL: [WindowKind; 3] = [WindowKind::Pre, WindowKind::Post, WindowKind::Session];

    /// Contract string, byte-identical to the Python constant.
    pub const fn code(self) -> &'static str {
        match self {
            WindowKind::Pre => "PRE",
            WindowKind::Post => "POST",
            WindowKind::Session => "SESSION",
        }
    }
}

// ── widths ──────────────────────────────────────────────────────────────────

/// Half-widths of a ledger-derived window, in minutes. All UNMEASURED_PRIOR.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct WindowSpec {
    /// Minutes before the scheduled instant.
    pub pre_minutes: i64,
    /// Minutes after the scheduled instant.
    pub post_minutes: i64,
}

/// Window width for a ledger-derived event kind.
///
/// `None` for the four rule-derived KR kinds, which have no `scheduled_at_utc`
/// and therefore no `PRE`/`POST` arms. A ledger row whose kind lands here as
/// `None` is skipped, never given a fabricated width.
pub const fn window_spec(kind: EventKind) -> Option<WindowSpec> {
    let spec = match kind {
        // Decision 14:00 ET + press conference (~15:00 ET): the tail is longer.
        EventKind::UsFomc => WindowSpec {
            pre_minutes: 180,
            post_minutes: 120,
        },
        EventKind::UsCpi
        | EventKind::UsCoreCpi
        | EventKind::UsNfp
        | EventKind::UsPpi
        | EventKind::UsPce
        | EventKind::UsGdp
        | EventKind::KrCpi
        | EventKind::KrEmployment
        | EventKind::KrIndustrialActivity => WindowSpec {
            pre_minutes: 60,
            post_minutes: 60,
        },
        EventKind::KrOptionExpiry
        | EventKind::KrQuadWitching
        | EventKind::KrMsciRebalance
        | EventKind::KrEarningsSeason => return None,
    };
    Some(spec)
}

/// 14:50 KST — start of the closing-auction tail window for KR expiry and MSCI
/// effective sessions; 30 minutes before continuous matching ends (15:20).
/// UNMEASURED_PRIOR. Its end is [`KR_SESSION_COMPLETE`].
const KR_SESSION_TAIL_START_HM: (u8, u8) = (14, 50);

/// 10:00 KST — end of the KR opening window that digests an overnight release.
/// UNMEASURED_PRIOR. Its start is [`KR_CONTINUOUS_OPEN`].
const KR_OVERNIGHT_CARRY_END_HM: (u8, u8) = (10, 0);

/// 14:50 KST, the auction-tail window start.
///
/// Fallible only because [`LocalMinute`]'s constructor is: the literal above is
/// in range, which `tests/golden_event_windows.rs` pins.
pub fn kr_session_tail_start() -> Result<LocalMinute, KernelError> {
    LocalMinute::new(KR_SESSION_TAIL_START_HM.0, KR_SESSION_TAIL_START_HM.1)
}

/// 10:00 KST, the overnight-carry window end. See [`kr_session_tail_start`].
pub fn kr_overnight_carry_end() -> Result<LocalMinute, KernelError> {
    LocalMinute::new(KR_OVERNIGHT_CARRY_END_HM.0, KR_OVERNIGHT_CARRY_END_HM.1)
}

/// Statutory filing deadline for a quarterly/half-year report, in days after
/// quarter end.
pub const STATUTORY_QUARTER_DAYS: i64 = 45;
/// Statutory filing deadline for the annual report (Q4), in days after quarter
/// end.
pub const STATUTORY_ANNUAL_DAYS: i64 = 90;
/// Earnings-season window = this many days before the statutory deadline.
/// UNMEASURED_PRIOR.
pub const EARNINGS_SEASON_LEAD_DAYS: i64 = 14;

/// Calendar days scanned when resolving the open day before/after a date.
pub const OPEN_DAY_SCAN_DAYS: usize = 10;

/// MSCI quarterly review effective dates, **as announced by MSCI** ("as of the
/// close of"), as `(year, month, day)`.
///
/// Primary source = MSCI press release 2026-08-12 (`ir_dates.pdf`, "the next
/// eight index review dates") plus the August-2026 review release. There is no
/// rule fallback on purpose: the folk rule ("last business day of Feb/May/Aug/
/// Nov") disagrees with reality (the Aug-2025 review was effective 8/26, the
/// Nov-2026 review 12/01), so a date past this table is reported as unresolved
/// rather than guessed.
pub const MSCI_ANNOUNCED_EFFECTIVE_DATES: [(i32, u32, u32); 9] = [
    (2026, 8, 31), // August 2026 review
    (2026, 12, 1), // November 2026 review
    (2027, 3, 1),  // February 2027 review
    (2027, 5, 28), // May 2027 review
    (2027, 9, 1),  // August 2027 review
    (2027, 12, 1), // November 2027 review
    (2028, 3, 1),  // February 2028 review
    (2028, 6, 1),  // May 2028 review
    (2028, 9, 1),  // August 2028 review
];

/// Provenance string stamped on an MSCI-derived window.
pub const MSCI_DATES_SOURCE: &str =
    "MSCI press release 2026-08-12 (ir_dates.pdf) + Aug-2026 review release";

/// The announced MSCI effective dates as civil dates.
pub fn msci_announced_effective_dates() -> Result<Vec<NaiveDate>, KernelError> {
    MSCI_ANNOUNCED_EFFECTIVE_DATES
        .into_iter()
        .map(|(year, month, day)| ymd(year, month, day))
        .collect()
}

// ── results ─────────────────────────────────────────────────────────────────

/// Where a window came from. Renders byte-identically to the Python `source`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum WindowSource {
    /// `LEDGER:<event_id>`.
    Ledger(String),
    /// `RULE:<KIND>`.
    Rule(EventKind),
    /// `RULE:<KIND>:<quarter_end>` — the earnings-season window carries the
    /// quarter end it was derived from.
    RuleQuarter {
        /// Event kind (always [`EventKind::KrEarningsSeason`] today).
        kind: EventKind,
        /// Quarter end whose statutory deadline opened the window.
        quarter_end: NaiveDate,
    },
    /// `ANNOUNCED:<source>` — a published table rather than a derived rule.
    Announced(&'static str),
}

impl WindowSource {
    /// The Python `source` string.
    pub fn render(&self) -> String {
        match self {
            WindowSource::Ledger(event_id) => format!("LEDGER:{event_id}"),
            WindowSource::Rule(kind) => format!("RULE:{}", kind.code()),
            WindowSource::RuleQuarter { kind, quarter_end } => {
                format!("RULE:{}:{quarter_end}", kind.code())
            }
            WindowSource::Announced(source) => format!("ANNOUNCED:{source}"),
        }
    }
}

/// One active window. Instants are UTC nanoseconds; both ends are inclusive.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EventWindow {
    /// Which event opened it.
    pub event_kind: EventKind,
    /// Which arm of the event it is.
    pub window_kind: WindowKind,
    /// Inclusive start (UTC ns).
    pub starts_at_ns: i64,
    /// Inclusive end (UTC ns).
    pub ends_at_ns: i64,
    /// Provenance.
    pub source: WindowSource,
}

impl EventWindow {
    /// Observation tag for this window's event kind.
    pub fn tag(&self) -> String {
        self.event_kind.tag()
    }
}

/// Why a window could **not** be decided.
///
/// Folding "no window" and "cannot tell" into one empty list is how an entry
/// next to an event gets silently recorded as outside every window, so the two
/// are separate outputs (原則 D). Each variant renders byte-identically to the
/// Python reason string.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum UnresolvedReason {
    /// A date's open/closed status is unknown while walking to an open day.
    KrCalendarUnknown(NaiveDate),
    /// Today's open/closed status is unknown, so no rule window is decided.
    KrCalendarUnknownRuleWindows(NaiveDate),
    /// No open day within [`OPEN_DAY_SCAN_DAYS`] going backwards.
    KrCalendarNoOpenDayBefore {
        /// Date the backwards walk started from.
        day: NaiveDate,
        /// Days scanned.
        max_back: usize,
    },
    /// No open day within [`OPEN_DAY_SCAN_DAYS`] going forwards.
    KrCalendarNoOpenDayAfter {
        /// Date the forwards walk started from.
        day: NaiveDate,
        /// Days scanned.
        max_forward: usize,
    },
    /// No open-day predicate was injected at all.
    KrCalendarNotInjected,
    /// The date is past the last announced MSCI effective date.
    MsciDatesBeyondAnnouncedHorizon {
        /// The decision date.
        today: NaiveDate,
        /// Last announced effective date.
        horizon: NaiveDate,
    },
    /// Ledger rows whose scheduled instant could not be read.
    LedgerRowUnusable {
        /// How many rows.
        rows: usize,
    },
}

impl UnresolvedReason {
    /// Stable prefix of [`UnresolvedReason::message`].
    pub const fn code(&self) -> &'static str {
        match self {
            UnresolvedReason::KrCalendarUnknown(_)
            | UnresolvedReason::KrCalendarUnknownRuleWindows(_) => "KR_CALENDAR_UNKNOWN",
            UnresolvedReason::KrCalendarNoOpenDayBefore { .. }
            | UnresolvedReason::KrCalendarNoOpenDayAfter { .. } => "KR_CALENDAR_NO_OPEN_DAY",
            UnresolvedReason::KrCalendarNotInjected => "KR_CALENDAR_NOT_INJECTED",
            UnresolvedReason::MsciDatesBeyondAnnouncedHorizon { .. } => {
                "MSCI_DATES_BEYOND_ANNOUNCED_HORIZON"
            }
            UnresolvedReason::LedgerRowUnusable { .. } => "LEDGER_ROW_UNUSABLE",
        }
    }

    /// The Python reason string, byte for byte.
    pub fn message(&self) -> String {
        match self {
            UnresolvedReason::KrCalendarUnknown(date) => {
                format!("KR_CALENDAR_UNKNOWN: {date} 개장 여부가 KR 거래일 달력에 없음")
            }
            UnresolvedReason::KrCalendarUnknownRuleWindows(date) => {
                format!(
                    "KR_CALENDAR_UNKNOWN: {date} 개장 여부가 KR 거래일 달력에 없음 — 규칙 창 판정 보류"
                )
            }
            UnresolvedReason::KrCalendarNoOpenDayBefore { day, max_back } => {
                format!("KR_CALENDAR_NO_OPEN_DAY: {day} 이전 {max_back}일 내 개장일 없음")
            }
            UnresolvedReason::KrCalendarNoOpenDayAfter { day, max_forward } => {
                format!("KR_CALENDAR_NO_OPEN_DAY: {day} 이후 {max_forward}일 내 개장일 없음")
            }
            UnresolvedReason::KrCalendarNotInjected => {
                "KR_CALENDAR_NOT_INJECTED: 휴장 캘린더 미주입 — 규칙 창 판정 보류".to_string()
            }
            UnresolvedReason::MsciDatesBeyondAnnouncedHorizon { today, horizon } => format!(
                "MSCI_DATES_BEYOND_ANNOUNCED_HORIZON: {today} > {horizon} — 다음 8회 공표로 표 갱신 필요"
            ),
            UnresolvedReason::LedgerRowUnusable { rows } => {
                format!("LEDGER_ROW_UNUSABLE: 예정 시각을 못 읽은 발표 행 {rows}건")
            }
        }
    }
}

/// The verdict for one decision instant.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct EventWindowScan {
    windows: Vec<EventWindow>,
    unresolved: Vec<UnresolvedReason>,
}

impl EventWindowScan {
    /// Builds a scan result, deduplicating `unresolved` while preserving first
    /// appearance (Python `dict.fromkeys`).
    pub fn new(windows: Vec<EventWindow>, unresolved: Vec<UnresolvedReason>) -> EventWindowScan {
        let mut deduped: Vec<UnresolvedReason> = Vec::with_capacity(unresolved.len());
        for reason in unresolved {
            if !deduped.contains(&reason) {
                deduped.push(reason);
            }
        }
        EventWindowScan {
            windows,
            unresolved: deduped,
        }
    }

    /// Active windows, sorted by `(starts_at, event_kind code, window_kind code)`.
    pub fn windows(&self) -> &[EventWindow] {
        &self.windows
    }

    /// Reasons a window could not be decided.
    pub fn unresolved(&self) -> &[UnresolvedReason] {
        &self.unresolved
    }

    /// Rendered unresolved reasons, in the Python order.
    pub fn unresolved_messages(&self) -> Vec<String> {
        self.unresolved
            .iter()
            .map(UnresolvedReason::message)
            .collect()
    }

    /// Distinct event kinds of the active windows, sorted by contract string.
    ///
    /// Sorted on [`EventKind::code`] rather than declaration order, because
    /// the Python original sorts the strings.
    pub fn event_kinds(&self) -> Vec<EventKind> {
        let mut kinds: Vec<EventKind> = self.windows.iter().map(|w| w.event_kind).collect();
        kinds.sort_by_key(|kind| kind.code());
        kinds.dedup();
        kinds
    }

    /// Observation tags for [`EventWindowScan::event_kinds`].
    pub fn tags(&self) -> Vec<String> {
        self.event_kinds().into_iter().map(EventKind::tag).collect()
    }
}

/// A collected macro-release row, reduced to the four fields this kernel reads.
///
/// `scheduled_at_utc_ns == None` means the collector's instant could not be
/// read (unparseable, or naive with no offset — an adapter must refuse those
/// rather than assume UTC); it feeds the `LEDGER_ROW_UNUSABLE` count exactly as
/// Python's `_parse_instant` returning `None` does.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MacroReleaseRow {
    /// Ledger `kind` (untrimmed, as stored).
    pub kind: String,
    /// Ledger `country`; `None`/empty = a legacy US-only row.
    pub country: Option<String>,
    /// Scheduled instant, UTC nanoseconds.
    pub scheduled_at_utc_ns: Option<i64>,
    /// Ledger `event_id`; `None`/empty falls back to the event kind.
    pub event_id: Option<String>,
}

// ── date helpers ────────────────────────────────────────────────────────────

fn ymd(year: i32, month: u32, day: u32) -> Result<NaiveDate, KernelError> {
    NaiveDate::from_ymd_opt(year, month, day).ok_or_else(|| KernelError::InvalidParameter {
        name: "date",
        reason: format!("{year:04}-{month:02}-{day:02} is not a civil date"),
    })
}

fn shift_days(date: NaiveDate, days: i64) -> Result<NaiveDate, KernelError> {
    let shifted = if days >= 0 {
        date.checked_add_days(Days::new(days as u64))
    } else {
        date.checked_sub_days(Days::new(days.unsigned_abs()))
    };
    shifted.ok_or_else(|| KernelError::InvalidParameter {
        name: "date",
        reason: format!("{date} shifted by {days} days leaves the representable range"),
    })
}

const fn kst() -> Tz {
    market_tz(MarketId::Kr)
}

/// Exchange-local (KST) civil date of a UTC instant.
fn kst_date(at_utc_ns: i64) -> NaiveDate {
    local_datetime(at_utc_ns, kst()).date_naive()
}

/// KST wall-clock minute on `day` as a UTC instant.
///
/// `earliest()` mirrors Python's `datetime.combine(..., tzinfo=KST)` with
/// `fold=0`. KST has had no DST since 1988, so neither the ambiguous nor the
/// nonexistent branch is reachable for this zone; a gap would be refused rather
/// than silently shifted.
fn kst_instant(day: NaiveDate, minute: LocalMinute) -> Result<i64, KernelError> {
    let naive = day
        .and_hms_opt(u32::from(minute.hour()), u32::from(minute.minute()), 0)
        .ok_or_else(|| KernelError::InvalidParameter {
            name: "minute",
            reason: format!(
                "{day} {:02}:{:02} is not a civil time",
                minute.hour(),
                minute.minute()
            ),
        })?;
    let local = kst()
        .from_local_datetime(&naive)
        .earliest()
        .ok_or_else(|| KernelError::CalendarUnknown(format!("{naive} does not exist in KST")))?;
    local
        .timestamp_nanos_opt()
        .ok_or_else(|| KernelError::InvalidParameter {
            name: "day",
            reason: format!("{naive} KST leaves the nanosecond range"),
        })
}

fn kst_window(
    day: NaiveDate,
    start: LocalMinute,
    end: LocalMinute,
) -> Result<(i64, i64), KernelError> {
    Ok((kst_instant(day, start)?, kst_instant(day, end)?))
}

const MINUTE_NS: i64 = 60 * 1_000_000_000;

fn shift_minutes(at_utc_ns: i64, minutes: i64) -> Result<i64, KernelError> {
    minutes
        .checked_mul(MINUTE_NS)
        .and_then(|delta| at_utc_ns.checked_add(delta))
        .ok_or(KernelError::Overflow)
}

/// The `nth` `weekday` (Mon = 0) of `year`-`month`.
///
/// Three lines of arithmetic, deliberately **not** shared with the NYSE
/// calendar's private helper: the Python original states the same (it is
/// arithmetic, not calendar data), and `crate::calendar::us_rules` keeps its
/// copy private.
fn nth_weekday(year: i32, month: u32, weekday: u32, nth: u32) -> Result<NaiveDate, KernelError> {
    let first = ymd(year, month, 1)?;
    let offset = (weekday + 7 - first.weekday().num_days_from_monday()) % 7;
    shift_days(first, i64::from(offset) + 7 * i64::from(nth - 1))
}

/// The last trading day of the KR monthly option of `year`-`month`: the second Thursday, or the
/// previous open day when it is closed (KRX rule) — the session [`active_event_windows`] opens the
/// `KR_OPTION_EXPIRY` window on, and the expiry the desk's option block names.
pub fn kr_option_expiry(
    year: i32,
    month: u32,
    calendar: &dyn TradingDayVerdict,
) -> Result<OpenDaySearch, KernelError> {
    Ok(previous_open_day(nth_weekday(year, month, 3, 2)?, calendar))
}

// ── open-day walks ──────────────────────────────────────────────────────────

/// Result of walking to the nearest open day.
///
/// Python returns `(date | None, reason | None)` and never both; the enum makes
/// that exact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenDaySearch {
    /// The open day found.
    Found(NaiveDate),
    /// No verdict is possible; the reason is reported upwards.
    Unresolved(UnresolvedReason),
}

/// First open day at or before `day`.
///
/// KRX expiry rule: "if the expiry date is a holiday, the previous trading
/// day". An unknown verdict folded into "open" would fire the expiry window one
/// day off, so the walk gives up and reports the reason instead.
pub fn previous_open_day(day: NaiveDate, calendar: &dyn TradingDayVerdict) -> OpenDaySearch {
    let mut cursor = day;
    for _ in 0..OPEN_DAY_SCAN_DAYS {
        match calendar.is_open_day(cursor) {
            None => return OpenDaySearch::Unresolved(UnresolvedReason::KrCalendarUnknown(cursor)),
            Some(true) => return OpenDaySearch::Found(cursor),
            Some(false) => {}
        }
        match shift_days(cursor, -1) {
            Ok(previous) => cursor = previous,
            Err(_) => break,
        }
    }
    OpenDaySearch::Unresolved(UnresolvedReason::KrCalendarNoOpenDayBefore {
        day,
        max_back: OPEN_DAY_SCAN_DAYS,
    })
}

/// First open day at or after `day`.
///
/// MSCI policy: when the announced effective date is a market holiday, the
/// rebalance prints on the **next** trading day at the prior close — so the
/// execution session is forwards, not backwards.
pub fn next_open_day(day: NaiveDate, calendar: &dyn TradingDayVerdict) -> OpenDaySearch {
    let mut cursor = day;
    for _ in 0..OPEN_DAY_SCAN_DAYS {
        match calendar.is_open_day(cursor) {
            None => return OpenDaySearch::Unresolved(UnresolvedReason::KrCalendarUnknown(cursor)),
            Some(true) => return OpenDaySearch::Found(cursor),
            Some(false) => {}
        }
        match shift_days(cursor, 1) {
            Ok(next) => cursor = next,
            Err(_) => break,
        }
    }
    OpenDaySearch::Unresolved(UnresolvedReason::KrCalendarNoOpenDayAfter {
        day,
        max_forward: OPEN_DAY_SCAN_DAYS,
    })
}

/// Whether `today` is an MSCI rebalance execution session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MsciVerdict {
    /// `today` is the execution session of an announced review.
    RebalanceSession,
    /// `today` is certainly not one.
    NotRebalanceSession,
    /// Undecidable; the reason is reported upwards.
    Unresolved(UnresolvedReason),
}

/// Is `today` the execution session of an announced MSCI quarterly review?
///
/// Past the announced horizon the answer is [`MsciVerdict::Unresolved`] — the
/// table is refreshed from the next review release rather than extrapolated.
pub fn msci_rebalance_session(
    today: NaiveDate,
    calendar: &dyn TradingDayVerdict,
) -> Result<MsciVerdict, KernelError> {
    let announced = msci_announced_effective_dates()?;
    let Some(horizon) = announced.last().copied() else {
        return Err(KernelError::InvalidParameter {
            name: "MSCI_ANNOUNCED_EFFECTIVE_DATES",
            reason: "the announced table is empty".to_string(),
        });
    };
    if today > horizon {
        return Ok(MsciVerdict::Unresolved(
            UnresolvedReason::MsciDatesBeyondAnnouncedHorizon { today, horizon },
        ));
    }
    for effective in announced {
        if effective > today {
            break;
        }
        match next_open_day(effective, calendar) {
            OpenDaySearch::Unresolved(reason) => return Ok(MsciVerdict::Unresolved(reason)),
            OpenDaySearch::Found(session) => {
                if session == today {
                    return Ok(MsciVerdict::RebalanceSession);
                }
            }
        }
    }
    Ok(MsciVerdict::NotRebalanceSession)
}

/// The most recent quarter end on or before `day`.
pub fn quarter_end_on_or_before(day: NaiveDate) -> Result<NaiveDate, KernelError> {
    for (month, last) in [(12, 31), (9, 30), (6, 30), (3, 31)] {
        let candidate = ymd(day.year(), month, last)?;
        if candidate <= day {
            return Ok(candidate);
        }
    }
    ymd(day.year() - 1, 12, 31)
}

/// Statutory filing deadline for that quarter's report, in days.
///
/// Q4 (annual report) = [`STATUTORY_ANNUAL_DAYS`], otherwise
/// [`STATUTORY_QUARTER_DAYS`]. Owned here; the per-symbol earnings-calendar
/// provider reads the same function rather than copying the numbers.
pub fn statutory_filing_days(quarter_end: NaiveDate) -> i64 {
    if quarter_end.month() == 12 {
        STATUTORY_ANNUAL_DAYS
    } else {
        STATUTORY_QUARTER_DAYS
    }
}

// ── window assembly ─────────────────────────────────────────────────────────

fn session_window(
    now_utc_ns: i64,
    today: NaiveDate,
    kind: EventKind,
    bounds: (LocalMinute, LocalMinute),
    source: WindowSource,
) -> Result<Option<EventWindow>, KernelError> {
    let (starts, ends) = kst_window(today, bounds.0, bounds.1)?;
    if !(starts..=ends).contains(&now_utc_ns) {
        return Ok(None);
    }
    Ok(Some(EventWindow {
        event_kind: kind,
        window_kind: WindowKind::Session,
        starts_at_ns: starts,
        ends_at_ns: ends,
        source,
    }))
}

/// KR opening window that digests a release printed after the previous close.
///
/// A 03:00 KST FOMC can never be caught by a `PRE`/`POST` arm, because KR entry
/// decisions only happen between 09:00 and 15:30 KST. The real transmission
/// path is the next KR open, and that is this window.
fn overnight_carry_window(
    now_utc_ns: i64,
    scheduled_ns: i64,
    kind: EventKind,
    source: &WindowSource,
) -> Result<Option<EventWindow>, KernelError> {
    let today = kst_date(now_utc_ns);
    let (starts, ends) = kst_window(today, KR_CONTINUOUS_OPEN, kr_overnight_carry_end()?)?;
    if !(starts..=ends).contains(&now_utc_ns) {
        return Ok(None);
    }
    // Only releases printed between the previous close (15:30 KST yesterday)
    // and today's open. After a long holiday that span widens, which is the
    // honest fact and needs no calendar.
    let prev_close = kst_instant(shift_days(today, -1)?, KR_SESSION_COMPLETE)?;
    if !(scheduled_ns > prev_close && scheduled_ns <= starts) {
        return Ok(None);
    }
    Ok(Some(EventWindow {
        event_kind: kind,
        window_kind: WindowKind::Session,
        starts_at_ns: starts,
        ends_at_ns: ends,
        source: source.clone(),
    }))
}

fn ledger_windows(
    now_utc_ns: i64,
    market: MarketId,
    rows: &[MacroReleaseRow],
) -> Result<(Vec<EventWindow>, Vec<UnresolvedReason>), KernelError> {
    let mut windows: Vec<EventWindow> = Vec::new();
    let mut unresolved: Vec<UnresolvedReason> = Vec::new();
    let mut unparsed = 0usize;
    for row in rows {
        let kind = row.kind.trim();
        // A row with no `country` is a legacy US-only row (same fallback as the
        // export surface).
        let country_raw = match row.country.as_deref() {
            None | Some("") => "US",
            Some(country) => country,
        };
        let Ok(country) = MarketId::from_code(&country_raw.trim().to_uppercase()) else {
            continue;
        };
        if kind.is_empty() {
            continue;
        }
        let Some(event_kind) = EventKind::from_ledger(country, kind) else {
            continue;
        };
        // Outside the tracked vocabulary: no window is invented.
        let Some(spec) = window_spec(event_kind) else {
            continue;
        };
        let Some(scheduled) = row.scheduled_at_utc_ns else {
            unparsed += 1;
            continue;
        };
        // KR looks at US releases too (digested overnight — see the carry
        // window below); US does not look at KR releases, because there is no
        // transmission path and a window without one would be fabricated.
        if market == MarketId::Us && country != MarketId::Us {
            continue;
        }
        let event_id = match row.event_id.as_deref() {
            None | Some("") => event_kind.code().to_string(),
            Some(id) => id.to_string(),
        };
        let source = WindowSource::Ledger(event_id);
        let pre_start = shift_minutes(scheduled, -spec.pre_minutes)?;
        let post_end = shift_minutes(scheduled, spec.post_minutes)?;
        if (pre_start..=scheduled).contains(&now_utc_ns) {
            windows.push(EventWindow {
                event_kind,
                window_kind: WindowKind::Pre,
                starts_at_ns: pre_start,
                ends_at_ns: scheduled,
                source: source.clone(),
            });
        } else if scheduled < now_utc_ns && now_utc_ns <= post_end {
            windows.push(EventWindow {
                event_kind,
                window_kind: WindowKind::Post,
                starts_at_ns: scheduled,
                ends_at_ns: post_end,
                source: source.clone(),
            });
        }
        if market == MarketId::Kr
            && let Some(carry) = overnight_carry_window(now_utc_ns, scheduled, event_kind, &source)?
        {
            windows.push(carry);
        }
    }
    if unparsed > 0 {
        unresolved.push(UnresolvedReason::LedgerRowUnusable { rows: unparsed });
    }
    Ok((windows, unresolved))
}

/// KR rule schedules (expiry, witching, MSCI, earnings season) that are
/// **active right now** — not merely "today is an expiry day". Noon on an
/// expiry day is an expiry day but is not inside the 14:50 auction tail.
fn kr_rule_windows(
    now_utc_ns: i64,
    calendar: Option<&dyn TradingDayVerdict>,
) -> Result<(Vec<EventWindow>, Vec<UnresolvedReason>), KernelError> {
    let Some(calendar) = calendar else {
        return Ok((Vec::new(), vec![UnresolvedReason::KrCalendarNotInjected]));
    };
    let mut windows: Vec<EventWindow> = Vec::new();
    let mut unresolved: Vec<UnresolvedReason> = Vec::new();
    let today = kst_date(now_utc_ns);

    let Some(open_today) = calendar.is_open_day(today) else {
        return Ok((
            Vec::new(),
            vec![UnresolvedReason::KrCalendarUnknownRuleWindows(today)],
        ));
    };
    if !open_today {
        // A closed day has no session window. That is a fact, not a reason.
        return Ok((Vec::new(), Vec::new()));
    }

    let tail_start = kr_session_tail_start()?;

    // ① Option expiry = second Thursday (previous open day when closed);
    // ② Mar/Jun/Sep/Dec additionally carry futures expiry (quad witching).
    match kr_option_expiry(today.year(), today.month(), calendar)? {
        OpenDaySearch::Unresolved(reason) => unresolved.push(reason),
        OpenDaySearch::Found(expiry) if expiry == today => {
            if matches!(today.month(), 3 | 6 | 9 | 12) {
                // Index-arbitrage unwinds run all session, so the whole session
                // is the window.
                if let Some(window) = session_window(
                    now_utc_ns,
                    today,
                    EventKind::KrQuadWitching,
                    (KR_CONTINUOUS_OPEN, KR_SESSION_COMPLETE),
                    WindowSource::Rule(EventKind::KrQuadWitching),
                )? {
                    windows.push(window);
                }
            }
            if let Some(window) = session_window(
                now_utc_ns,
                today,
                EventKind::KrOptionExpiry,
                (tail_start, KR_SESSION_COMPLETE),
                WindowSource::Rule(EventKind::KrOptionExpiry),
            )? {
                windows.push(window);
            }
        }
        OpenDaySearch::Found(_) => {}
    }

    // ③ MSCI quarterly review effective session (announced table).
    match msci_rebalance_session(today, calendar)? {
        MsciVerdict::Unresolved(reason) => unresolved.push(reason),
        MsciVerdict::RebalanceSession => {
            if let Some(window) = session_window(
                now_utc_ns,
                today,
                EventKind::KrMsciRebalance,
                (tail_start, KR_SESSION_COMPLETE),
                WindowSource::Announced(MSCI_DATES_SOURCE),
            )? {
                windows.push(window);
            }
        }
        MsciVerdict::NotRebalanceSession => {}
    }

    // ④ Earnings season = the two weeks before the statutory filing deadline
    // of the last quarter end. Per-symbol report dates are a different axis and
    // are owned by the earnings-calendar provider; this is the market-wide
    // (DAY_LEVEL) regime only.
    let quarter_end = quarter_end_on_or_before(today)?;
    let deadline = shift_days(quarter_end, statutory_filing_days(quarter_end))?;
    let season_start = shift_days(deadline, -EARNINGS_SEASON_LEAD_DAYS)?;
    if (season_start..=deadline).contains(&today)
        && let Some(window) = session_window(
            now_utc_ns,
            today,
            EventKind::KrEarningsSeason,
            (KR_CONTINUOUS_OPEN, KR_SESSION_COMPLETE),
            WindowSource::RuleQuarter {
                kind: EventKind::KrEarningsSeason,
                quarter_end,
            },
        )?
    {
        windows.push(window);
    }
    Ok((windows, unresolved))
}

/// Every window active at `now_utc_ns` (both ends inclusive).
///
/// * `market` — the axis this decision stands on. Unlike the Python original
///   this is typed, so an unparseable market axis is refused by
///   `MarketId::from_code` at the caller's boundary instead of producing an
///   `UNKNOWN_MARKET` reason here.
/// * `macro_rows` — collected release rows. An empty slice is "zero ledger
///   input", **not** "no windows"; stamping that distinction belongs to the
///   reading layer.
/// * `calendar` — the KR open-day predicate. `None` = not injected, which
///   suspends the rule windows and reports
///   [`UnresolvedReason::KrCalendarNotInjected`].
pub fn active_event_windows(
    now_utc_ns: i64,
    market: MarketId,
    macro_rows: &[MacroReleaseRow],
    calendar: Option<&dyn TradingDayVerdict>,
) -> Result<EventWindowScan, KernelError> {
    let (mut windows, mut unresolved) = ledger_windows(now_utc_ns, market, macro_rows)?;
    if market == MarketId::Kr {
        let (rule_windows, rule_unresolved) = kr_rule_windows(now_utc_ns, calendar)?;
        windows.extend(rule_windows);
        unresolved.extend(rule_unresolved);
    }
    windows.sort_by(|left, right| {
        (
            left.starts_at_ns,
            left.event_kind.code(),
            left.window_kind.code(),
        )
            .cmp(&(
                right.starts_at_ns,
                right.event_kind.code(),
                right.window_kind.code(),
            ))
    });
    Ok(EventWindowScan::new(windows, unresolved))
}
