//! The earnings events a new entry is judged against (`earnings_events.v1`, OVERHAUL-1103 O-17).
//!
//! 정민님 2026-11-03 21:3x (SHOP, US-PAPER-1: an intraday candidate the AI never read, entered by
//! the rule on 11-02 and reported 11-03 before the open at −15 %): "실적 예상치나 주가 재무데이터
//! 보면서 예상치 부합·하회할 것 같은 거 예상해서 들어가거나 아니라면 미루거나 해야". The forward
//! schedule was collected (Finnhub `/calendar/earnings`, the DART IR notices, the periodic-report
//! pattern) and nothing on the entry path read it.
//!
//! # The file ([`EarningsFile`])
//!
//! One file a market below the data root's `state` ([`file_path`]: `earnings_events/<M>.json`),
//! written whole through a temporary file and a rename by the desk collector's `earnings_events`
//! axis (`stock-host` `desk_collect::earnings_events`) from what is already stored: the US from the
//! Finnhub calendar reads (with the consensus of each read — the revision — and the stored
//! `/stock/earnings` quarters), the KR from the DART IR notices (`기업설명회(IR)개최` with a stated
//! day, the results among its purposes) and, failing one, the periodic-report pattern or deadline,
//! marked [`EarningsEvent::estimated`] — a filing deadline is not the day the market reacts, so an
//! estimated event never gates (it is shown as what it is).
//!
//! # The window ([`reaction_sessions`], [`ahead`])
//!
//! The session an event's result is first traded in (its reaction session): a before-the-open
//! (`BMO`) or in-session (`DURING`) report on a trading day reacts that day; an after-the-close
//! (`AMC`) one the next trading day; an `UNKNOWN` hour either — both are read. Counting the
//! decision's session as 0, an event whose reaction session is 1 … `window` sessions ahead (default
//! [`DEFAULT_WINDOW_SESSIONS`] = 2: today after the close, the next session at any hour, the one
//! after before the open), or one in today's session itself (`DURING`), is **in the window**. One
//! that reacted at or before session 0 has passed: the gate lifts and the candidate is judged as
//! before ("미루거나": deferred, never dropped).
//!
//! # The admission ([`admission`])
//!
//! | what is known | the new entry |
//! |---|---|
//! | no event in the window | goes on (an event known further out is stated on the capital link) |
//! | an event in the window, the AI's review of the setup `FINAL` with an [`EarningsView`] expecting a reaction `UP` at confidence `MID` or `HIGH` | goes on, the view stated |
//! | an event in the window, the AI `FINAL` without such a view | refused [`AI_EARNINGS_DEFER`] (the AI's verdict, for entry purposes, is a watch) |
//! | an event in the window, no AI verdict (no file, not reviewed, a failed review — the SHOP path) | refused [`GATE_EARNINGS_AHEAD`] |
//! | the date not known, or its source stale with no event in the window | goes on, [`EARNINGS_DATE_MISSING`] stated with why — never read as "no earnings" |
//!
//! A source read too long ago ([`EarningsFile::stale_after_days`]) that still states an event in the
//! window refuses as a fresh one does: the date it states is the best known one, and refusing only
//! narrows. The gate reads new entries only: no held lot's management, stop, protective exit or
//! add reads it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

/// The file's schema.
pub const SCHEMA: &str = "earnings_events.v1";

/// The files' directory below the data root's `state`.
pub const DIR: &str = "earnings_events";

/// The refusal of a new entry with an earnings event in the window and no AI view admitting it.
pub const GATE_EARNINGS_AHEAD: &str = "GATE_EARNINGS_AHEAD";

/// The refusal of a new entry the AI made final without an earnings view admitting the event.
pub const AI_EARNINGS_DEFER: &str = "AI_EARNINGS_DEFER";

/// The evidence of a candidate whose next earnings date is not known (never "no earnings").
pub const EARNINGS_DATE_MISSING: &str = "EARNINGS_DATE_MISSING";

/// The note of a held lot's earnings event within [`HELD_LOOKAHEAD_SESSIONS`].
pub const LOT_EARNINGS_AHEAD: &str = "LOT_EARNINGS_AHEAD";

/// The window's default, in sessions after the decision's (`runner.earnings_window_sessions`).
pub const DEFAULT_WINDOW_SESSIONS: u32 = 2;

/// How far ahead a held lot's event is shown, in sessions.
pub const HELD_LOOKAHEAD_SESSIONS: u32 = 5;

/// The furthest a session index is counted, in calendar days.
const SEARCH_DAYS: i64 = 60;

/// An event more calendar days than this after the decision's session is in no window (ten
/// sessions at most) and its sessions are not counted ([`ahead`]).
pub const NEAR_DAYS: i64 = 30;

/// The file of `market` (`KR` | `US`) below the data root's `state` directory.
#[must_use]
pub fn file_path(state: &Path, market: &str) -> PathBuf {
    state.join(DIR).join(format!("{market}.json"))
}

/// When in the day a report is published.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EarningsHour {
    /// Before the regular open.
    Bmo,
    /// After the regular close.
    Amc,
    /// During the regular session.
    During,
    /// Not stated.
    Unknown,
}

impl EarningsHour {
    /// The contract code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            EarningsHour::Bmo => "BMO",
            EarningsHour::Amc => "AMC",
            EarningsHour::During => "DURING",
            EarningsHour::Unknown => "UNKNOWN",
        }
    }

    /// The desk's words.
    #[must_use]
    pub const fn ko(self) -> &'static str {
        match self {
            EarningsHour::Bmo => "장전",
            EarningsHour::Amc => "장후",
            EarningsHour::During => "장중",
            EarningsHour::Unknown => "시각 미정",
        }
    }

    /// Finnhub's `hour` (`bmo` · `amc` · `dmh` · blank).
    #[must_use]
    pub fn of_finnhub(hour: &str) -> EarningsHour {
        match hour.trim().to_ascii_lowercase().as_str() {
            "bmo" => EarningsHour::Bmo,
            "amc" => EarningsHour::Amc,
            "dmh" => EarningsHour::During,
            _ => EarningsHour::Unknown,
        }
    }

    /// A KR IR notice's stated KST time (`HH:MM`): before 09:00 = before the open, before 15:30 =
    /// in the session, else after the close; none = not stated.
    #[must_use]
    pub fn of_kst_time(time: Option<&str>) -> EarningsHour {
        let Some(minutes) = time.and_then(|text| {
            let (hour, minute) = text.trim().split_once(':')?;
            Some(hour.parse::<u32>().ok()? * 60 + minute.parse::<u32>().ok()?)
        }) else {
            return EarningsHour::Unknown;
        };
        if minutes < 9 * 60 {
            EarningsHour::Bmo
        } else if minutes < 15 * 60 + 30 {
            EarningsHour::During
        } else {
            EarningsHour::Amc
        }
    }
}

/// Where an event's date comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EarningsSource {
    /// Finnhub `/calendar/earnings` (US).
    FinnhubCalendar,
    /// A DART IR notice with a stated day (KR).
    DartIr,
    /// The periodic-report filing day by the issuer's pattern (KR, estimated).
    KrPeriodicPattern,
    /// The periodic-report statutory deadline (KR, estimated).
    KrPeriodicDeadline,
}

impl EarningsSource {
    /// The contract code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            EarningsSource::FinnhubCalendar => "FINNHUB_CALENDAR",
            EarningsSource::DartIr => "DART_IR",
            EarningsSource::KrPeriodicPattern => "KR_PERIODIC_PATTERN",
            EarningsSource::KrPeriodicDeadline => "KR_PERIODIC_DEADLINE",
        }
    }
}

/// One scheduled earnings event of an instrument.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EarningsEvent {
    /// The publication day (market-local).
    pub date: NaiveDate,
    /// When in the day.
    pub hour: EarningsHour,
    /// Where the date comes from.
    pub source: EarningsSource,
    /// The date is an estimate (a pattern or a deadline), not an announced day: it never gates.
    pub estimated: bool,
    /// The fiscal period reported (`2026Q3`), when stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiscal: Option<String>,
    /// The consensus EPS of the source's read (US).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eps_estimate: Option<f64>,
    /// The consensus revenue of the source's read (US).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revenue_estimate: Option<f64>,
    /// The source's own words (the IR notice's purpose, the report's name), when it has some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The consensus of the next event as one stored read stated it (the revision across reads).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EstimateRead {
    /// The read's day.
    pub read_day: NaiveDate,
    /// The EPS consensus then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eps_estimate: Option<f64>,
    /// The revenue consensus then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revenue_estimate: Option<f64>,
}

/// One reported quarter against its consensus (the stored `/stock/earnings` rows, US).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportedQuarter {
    /// The fiscal period's end (`YYYY-MM-DD`).
    pub period: String,
    /// The reported EPS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<f64>,
    /// The consensus EPS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<f64>,
    /// The surprise in percent of the consensus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surprise_pct: Option<f64>,
}

/// What the file states of one instrument.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstrumentEarnings {
    /// The runner's instrument id (the ticker).
    pub symbol: String,
    /// The day of the source read the events come from.
    pub read_day: NaiveDate,
    /// When that read was stored (UTC ns).
    pub read_at_ns: i64,
    /// The events from the read's day on, ascending (estimated ones included, marked).
    pub events: Vec<EarningsEvent>,
    /// The next event's consensus as each stored read stated it, oldest first (US).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revisions: Vec<EstimateRead>,
    /// The latest four reported quarters, newest first (US).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reported: Vec<ReportedQuarter>,
    /// When the reported quarters were read (UTC ns).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_at_ns: Option<i64>,
}

/// One source's state at the file's production.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceState {
    /// The source.
    pub source: String,
    /// `OK`, `MISSING` (nothing stored) or `UNREADABLE`.
    pub status: String,
    /// The newest read it holds (UTC ns), when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_ns: Option<i64>,
    /// Why, when not `OK`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The file of one market.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EarningsFile {
    /// [`SCHEMA`].
    pub schema: String,
    /// `KR` or `US`.
    pub market: String,
    /// When it was written (UTC ns).
    pub produced_at_ns: i64,
    /// A read older than this many days (from the instant judged) is stale.
    pub stale_after_days: i64,
    /// Every source read, with its state.
    pub sources: Vec<SourceState>,
    /// What is known per instrument.
    pub instruments: BTreeMap<String, InstrumentEarnings>,
    /// The inputs it was made from (each source's generation, the day): the producer makes it
    /// again only when one moved.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, String>,
}

impl EarningsFile {
    /// Parses and checks a file (schema, market, events ascending).
    ///
    /// # Errors
    ///
    /// The first defect, in words.
    pub fn parse(text: &str) -> Result<EarningsFile, String> {
        let file: EarningsFile =
            serde_json::from_str(text).map_err(|e| format!("{SCHEMA}: {e}"))?;
        if file.schema != SCHEMA {
            return Err(format!("schema {:?} is not {SCHEMA}", file.schema));
        }
        if file.market != "KR" && file.market != "US" {
            return Err(format!("market {:?} is not KR or US", file.market));
        }
        for (symbol, row) in &file.instruments {
            if row
                .events
                .windows(2)
                .any(|pair| pair[0].date > pair[1].date)
            {
                return Err(format!("{symbol}: events not ascending"));
            }
        }
        Ok(file)
    }

    /// Whether every source of the file read (`OK`); the first that did not, in words.
    #[must_use]
    pub fn source_problem(&self) -> Option<String> {
        self.sources
            .iter()
            .find(|state| state.status != "OK")
            .map(|state| {
                format!(
                    "{} {}{}",
                    state.source,
                    state.status,
                    state
                        .detail
                        .as_deref()
                        .map_or_else(String::new, |detail| format!(" ({detail})"))
                )
            })
    }
}

/// An event's reaction sessions against the decision's session (module doc, "The window").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reaction {
    /// The earliest session the result may be first traded in (0 = the decision's).
    pub first: i64,
    /// The latest.
    pub last: i64,
    /// Whether it is reported inside the decision's own session (`DURING` on it).
    pub during_today: bool,
}

/// The first trading day on or after `day` (`None` past [`SEARCH_DAYS`]).
fn on_or_after(day: NaiveDate, trading: &dyn Fn(NaiveDate) -> bool) -> Option<NaiveDate> {
    (0..=SEARCH_DAYS)
        .filter_map(|ahead| day.checked_add_signed(chrono::Duration::days(ahead)))
        .find(|candidate| trading(*candidate))
}

/// The index of trading day `day` against the session `s0` (0 = `s0`; after it, the trading days
/// in `(s0, day]`; before it, minus those in `[day, s0)`).
fn index(s0: NaiveDate, day: NaiveDate, trading: &dyn Fn(NaiveDate) -> bool) -> i64 {
    let count = |from: NaiveDate, to: NaiveDate| -> i64 {
        // Trading days in [from, to): bounded by the search span.
        let days = (to - from).num_days().clamp(0, SEARCH_DAYS);
        let span = (0..days)
            .filter_map(|offset| from.checked_add_signed(chrono::Duration::days(offset)))
            .filter(|candidate| trading(*candidate))
            .count();
        i64::try_from(span).unwrap_or(i64::MAX)
    };
    match day.cmp(&s0) {
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => {
            count(s0.succ_opt().unwrap_or(s0), day.succ_opt().unwrap_or(day))
        }
        std::cmp::Ordering::Less => -count(day, s0),
    }
}

/// `event`'s reaction sessions against the decision's session `s0`, on the market calendar's
/// `trading` days (module doc, "The window"); `None` = no trading day within the search span.
#[must_use]
pub fn reaction_sessions(
    event: &EarningsEvent,
    s0: NaiveDate,
    trading: &dyn Fn(NaiveDate) -> bool,
) -> Option<Reaction> {
    let same = on_or_after(event.date, trading)?;
    let next = on_or_after(event.date.succ_opt()?, trading)?;
    let (first, last) = match event.hour {
        EarningsHour::Bmo | EarningsHour::During => (same, same),
        EarningsHour::Amc => (next, next),
        EarningsHour::Unknown => (same, next),
    };
    Some(Reaction {
        first: index(s0, first, trading),
        last: index(s0, last, trading),
        during_today: event.hour == EarningsHour::During && same == s0 && event.date == s0,
    })
}

impl Reaction {
    /// Whether it falls in a window of `window` sessions (module doc).
    #[must_use]
    pub fn in_window(self, window: u32) -> bool {
        let window = i64::from(window);
        self.during_today || (self.first.max(1) <= self.last.min(window))
    }

    /// Whether it has passed: every reaction session at or before the decision's, and not in it.
    #[must_use]
    pub fn passed(self) -> bool {
        self.last <= 0 && !self.during_today
    }
}

/// What is known of an instrument's earnings at a decision (the runner's reading, [`ahead`]).
#[derive(Clone, Debug, PartialEq)]
pub enum EarningsAhead {
    /// An announced event reacts in the window.
    InWindow {
        /// The event.
        event: EarningsEvent,
        /// Its reaction sessions.
        reaction: Reaction,
        /// The window judged.
        window: u32,
        /// The source read is older than the file's stale span (the date still refuses).
        stale: bool,
        /// The source read's day.
        read_day: NaiveDate,
    },
    /// No announced event in the window; the next one, when an announced one is known.
    Clear {
        /// The next announced event and its first reaction session (counted for an event within
        /// [`NEAR_DAYS`] only), when one is known.
        next: Option<(EarningsEvent, Option<i64>)>,
    },
    /// The date is not known — never "no earnings".
    Unknown {
        /// Why (`EARNINGS_FILE_MISSING`, `EARNINGS_NOT_COVERED`, `EARNINGS_SOURCE_STALE`,
        /// `EARNINGS_NONE_LISTED`, `EARNINGS_ESTIMATED_ONLY`, a source problem).
        cause: String,
        /// The estimated event, when only an estimate is known (KR pattern or deadline).
        estimate: Option<EarningsEvent>,
    },
}

impl EarningsAhead {
    /// The evidence words (`earnings=IN_WINDOW date=… hour=… source=…`).
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            EarningsAhead::InWindow {
                event,
                reaction,
                window,
                stale,
                read_day,
            } => format!(
                "earnings=IN_WINDOW date={} hour={} source={} sessions={}..{} window={window} read={read_day}{}",
                event.date,
                event.hour.code(),
                event.source.code(),
                reaction.first,
                reaction.last,
                if *stale { " stale=1" } else { "" }
            ),
            EarningsAhead::Clear {
                next: Some((event, first)),
            } => format!(
                "earnings=CLEAR next={} hour={} source={} sessions={}",
                event.date,
                event.hour.code(),
                event.source.code(),
                first.map_or_else(|| "far".to_owned(), |first| first.to_string())
            ),
            EarningsAhead::Clear { next: None } => "earnings=CLEAR next=none".to_owned(),
            EarningsAhead::Unknown { cause, estimate } => match estimate {
                Some(event) => format!(
                    "earnings={EARNINGS_DATE_MISSING} cause={cause} estimate={} source={}",
                    event.date,
                    event.source.code()
                ),
                None => format!("earnings={EARNINGS_DATE_MISSING} cause={cause}"),
            },
        }
    }
}

/// What `file` (none read = `None`) states of `symbol` for a decision in session `s0` read at
/// `today` (the market-local date of the instant), on the market calendar's `trading` days, with a
/// window of `window` sessions (module doc).
#[must_use]
pub fn ahead(
    file: Option<&EarningsFile>,
    symbol: &str,
    s0: NaiveDate,
    today: NaiveDate,
    window: u32,
    trading: &dyn Fn(NaiveDate) -> bool,
) -> EarningsAhead {
    let Some(file) = file else {
        return EarningsAhead::Unknown {
            cause: "EARNINGS_FILE_MISSING".to_owned(),
            estimate: None,
        };
    };
    let Some(row) = file.instruments.get(symbol) else {
        return EarningsAhead::Unknown {
            cause: file.source_problem().map_or_else(
                || "EARNINGS_NOT_COVERED".to_owned(),
                |problem| format!("EARNINGS_SOURCE_NOT_READ {problem}"),
            ),
            estimate: None,
        };
    };
    let stale = (today - row.read_day).num_days() > file.stale_after_days;
    // An event further than [`NEAR_DAYS`] calendar days out is in no window (at most ten sessions):
    // its sessions are not counted — the calendar is asked about the near days only.
    let near = |event: &&EarningsEvent| (event.date - s0).num_days() <= NEAR_DAYS;
    let announced: Vec<(&EarningsEvent, Reaction)> = row
        .events
        .iter()
        .filter(|event| !event.estimated)
        .filter(near)
        .filter_map(|event| Some((event, reaction_sessions(event, s0, trading)?)))
        .collect();
    if let Some((event, reaction)) = announced
        .iter()
        .find(|(_, reaction)| reaction.in_window(window))
    {
        return EarningsAhead::InWindow {
            event: (*event).clone(),
            reaction: *reaction,
            window,
            stale,
            read_day: row.read_day,
        };
    }
    let next = announced
        .iter()
        .find(|(_, reaction)| !reaction.passed())
        .map(|(event, reaction)| ((*event).clone(), Some(reaction.first)))
        .or_else(|| {
            row.events
                .iter()
                .filter(|event| !event.estimated)
                .find(|event| (event.date - s0).num_days() > NEAR_DAYS)
                .map(|event| (event.clone(), None))
        });
    if stale {
        return EarningsAhead::Unknown {
            cause: format!("EARNINGS_SOURCE_STALE read={}", row.read_day),
            estimate: None,
        };
    }
    if next.is_some() {
        return EarningsAhead::Clear { next };
    }
    let estimate = row
        .events
        .iter()
        .filter(|event| event.estimated)
        .find(|event| event.date >= today)
        .cloned();
    EarningsAhead::Unknown {
        cause: if estimate.is_some() {
            "EARNINGS_ESTIMATED_ONLY".to_owned()
        } else {
            "EARNINGS_NONE_LISTED".to_owned()
        },
        estimate,
    }
}

/// What the AI expects of the result against the consensus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EarningsExpect {
    /// Above it.
    Beat,
    /// About it.
    Inline,
    /// Below it.
    Miss,
    /// Cannot say.
    Unsure,
}

/// What the AI expects of the price's reaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EarningsReaction {
    /// Up.
    Up,
    /// About flat.
    Flat,
    /// Down.
    Down,
    /// Cannot say.
    Unsure,
}

/// How sure the AI is of its earnings view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EarningsConfidence {
    /// Thin.
    Low,
    /// The core holds.
    Mid,
    /// Strong.
    High,
}

/// The AI's view of an event in the window (`ai_candidate_review.v1` `earnings_view`), kept on its
/// review row (`ai_selection.v1`) for the gate and the measure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EarningsView {
    /// The result against the consensus.
    pub expect: EarningsExpect,
    /// The price's reaction.
    pub reaction: EarningsReaction,
    /// How sure.
    pub confidence: EarningsConfidence,
    /// The earnings block's fact ids it rests on.
    pub reasons: Vec<String>,
    /// The event it judged (`YYYY-MM-DD`), when the bundle stated one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_date: Option<String>,
}

impl EarningsView {
    /// Whether it admits an entry ahead of the event: a reaction `UP` at confidence `MID` or more.
    #[must_use]
    pub fn admits(&self) -> bool {
        self.reaction == EarningsReaction::Up && self.confidence >= EarningsConfidence::Mid
    }

    /// The evidence words.
    #[must_use]
    pub fn words(&self) -> String {
        format!(
            "expect={} reaction={} conf={}",
            code_of(&self.expect),
            code_of(&self.reaction),
            code_of(&self.confidence)
        )
    }
}

/// A unit enum's contract code (its serde name).
fn code_of<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The deploy's earnings settings (`runner.earnings`, `stock-host` `shadow_config`; OVERHAUL-1103
/// O-17 with the lead's 11-03 measurement, `#### 세부 — O-17`): the window, which markets gate, and
/// whether an AI view may admit an entry ahead of its event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarningsPolicy {
    /// The window in sessions after the decision's (default [`DEFAULT_WINDOW_SESSIONS`]).
    pub window_sessions: u32,
    /// Whether a US event in the window refuses a new entry (default off, 정민님 11-04 00:2x "막지 않고
    /// 표시·기록만": on clean replays the −1R tail is 18.5–18.7 % against 7.3 % without an event,
    /// but the same-fill-date mean is higher ahead of an event — +0.044R [−0.010, +0.097] at k 0–2,
    /// +0.058R [+0.002, +0.115] at k 1–5 — so a refusal gives up expected R; events are stated,
    /// shown and recorded).
    pub us_gate: bool,
    /// Whether a KR event in the window refuses a new entry (default off: no gap-through among
    /// 223 KR lots alive on a reaction day; KR events are stated and shown).
    pub kr_gate: bool,
    /// Whether the AI's final view (`UP` at `MID` or more) admits an entry ahead of its event
    /// (default off: no public predictor separated the reaction's sign, P(up) 0.50–0.54 — the
    /// views are recorded for the measure until they show skill).
    pub ai_exception: bool,
}

impl Default for EarningsPolicy {
    fn default() -> Self {
        EarningsPolicy {
            window_sessions: DEFAULT_WINDOW_SESSIONS,
            us_gate: false,
            kr_gate: false,
            ai_exception: false,
        }
    }
}

impl EarningsPolicy {
    /// Whether `market` (`KR` | `US`) gates.
    #[must_use]
    pub fn gates(&self, market: &str) -> bool {
        match market {
            "US" => self.us_gate,
            "KR" => self.kr_gate,
            _ => false,
        }
    }
}

/// The runner's reading of an instrument at a decision: what is known, and the policy it is
/// judged under (the host hands it to the planner through the sources).
#[derive(Clone, Debug, PartialEq)]
pub struct EarningsReading {
    /// What is known ([`ahead`]).
    pub ahead: EarningsAhead,
    /// Whether the instrument's market gates ([`EarningsPolicy::gates`]).
    pub gated: bool,
    /// Whether an AI view may admit ([`EarningsPolicy::ai_exception`]).
    pub ai_exception: bool,
}

/// The earnings admission of a new entry ([`admission`]).
#[derive(Clone, Debug, PartialEq)]
pub enum EarningsGate {
    /// Nothing in the window: goes on.
    Clear,
    /// The date is not known: goes on, stated ([`EARNINGS_DATE_MISSING`]).
    Missing {
        /// Why.
        cause: String,
    },
    /// In the window of a market that does not gate (KR by default): goes on, stated.
    Ungated,
    /// In the window, the AI's final view admits it (the exception on): goes on, stated.
    AdmittedByAi {
        /// The view.
        view: EarningsView,
    },
    /// In the window, the AI final without an admitting view (the exception on): refused
    /// [`AI_EARNINGS_DEFER`].
    Deferred {
        /// The view, when the AI gave one.
        view: Option<EarningsView>,
    },
    /// In the window and nothing admits it: refused [`GATE_EARNINGS_AHEAD`] (with the AI's view,
    /// when it gave one, for the measure).
    Refused {
        /// The AI's view, when its review is final with one.
        view: Option<EarningsView>,
    },
}

impl EarningsGate {
    /// Whether the entry is refused.
    #[must_use]
    pub fn refuses(&self) -> bool {
        matches!(
            self,
            EarningsGate::Deferred { .. } | EarningsGate::Refused { .. }
        )
    }
}

/// The admission of a new entry by the runner's reading (`None` = not read — as unknown) and the
/// AI's final review of the setup (`final_view`: `Some(view)` = final with that view or none,
/// `None` = no final verdict). A `WATCH` or `REJECT` is refused before this gate
/// (`GATE_AI_NOT_FINAL`).
#[must_use]
pub fn admission(
    reading: Option<&EarningsReading>,
    final_view: Option<Option<&EarningsView>>,
) -> EarningsGate {
    let Some(reading) = reading else {
        return EarningsGate::Missing {
            cause: "EARNINGS_NOT_READ".to_owned(),
        };
    };
    match &reading.ahead {
        EarningsAhead::Clear { .. } => EarningsGate::Clear,
        EarningsAhead::Unknown { cause, .. } => EarningsGate::Missing {
            cause: cause.clone(),
        },
        EarningsAhead::InWindow { .. } if !reading.gated => EarningsGate::Ungated,
        EarningsAhead::InWindow { .. } => match final_view {
            Some(Some(view)) if reading.ai_exception && view.admits() => {
                EarningsGate::AdmittedByAi { view: view.clone() }
            }
            Some(view) if reading.ai_exception => EarningsGate::Deferred {
                view: view.cloned(),
            },
            view => EarningsGate::Refused {
                view: view.flatten().cloned(),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    fn d(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    fn weekdays(day: NaiveDate) -> bool {
        day.weekday().num_days_from_monday() < 5
    }

    fn event(date: &str, hour: EarningsHour) -> EarningsEvent {
        EarningsEvent {
            date: d(date),
            hour,
            source: EarningsSource::FinnhubCalendar,
            estimated: false,
            fiscal: None,
            eps_estimate: Some(0.4684),
            revenue_estimate: Some(3.82e9),
            detail: None,
        }
    }

    fn file(symbol: &str, read_day: &str, events: Vec<EarningsEvent>) -> EarningsFile {
        let mut instruments = BTreeMap::new();
        instruments.insert(
            symbol.to_owned(),
            InstrumentEarnings {
                symbol: symbol.to_owned(),
                read_day: d(read_day),
                read_at_ns: 1,
                events,
                revisions: vec![],
                reported: vec![],
                reported_at_ns: None,
            },
        );
        EarningsFile {
            schema: SCHEMA.to_owned(),
            market: "US".to_owned(),
            produced_at_ns: 1,
            stale_after_days: 10,
            sources: vec![SourceState {
                source: "FINNHUB_CALENDAR".to_owned(),
                status: "OK".to_owned(),
                as_of_ns: Some(1),
                detail: None,
            }],
            instruments,
            inputs: BTreeMap::new(),
        }
    }

    fn at(f: &EarningsFile, symbol: &str, day: &str) -> EarningsAhead {
        ahead(
            Some(f),
            symbol,
            d(day),
            d(day),
            DEFAULT_WINDOW_SESSIONS,
            &weekdays,
        )
    }

    fn reading(ahead: EarningsAhead, gated: bool, ai_exception: bool) -> EarningsReading {
        EarningsReading {
            ahead,
            gated,
            ai_exception,
        }
    }

    fn view(reaction: EarningsReaction, confidence: EarningsConfidence) -> EarningsView {
        EarningsView {
            expect: EarningsExpect::Beat,
            reaction,
            confidence,
            reasons: vec!["ERN-NEXT".to_owned()],
            event_date: Some("2026-11-03".to_owned()),
        }
    }

    /// The window of the module doc, on Monday 2026-11-02 (Friday 11-06, weekend after).
    #[test]
    fn the_window_is_today_after_the_close_the_next_session_and_the_one_after_before_the_open() {
        let s0 = d("2026-11-02");
        let in_window = |date: &str, hour| {
            reaction_sessions(&event(date, hour), s0, &weekdays)
                .expect("reaction")
                .in_window(DEFAULT_WINDOW_SESSIONS)
        };
        // Today before the open: already traded.
        assert!(!in_window("2026-11-02", EarningsHour::Bmo));
        // Today during the session, after the close, at an unknown hour.
        assert!(in_window("2026-11-02", EarningsHour::During));
        assert!(in_window("2026-11-02", EarningsHour::Amc));
        assert!(in_window("2026-11-02", EarningsHour::Unknown));
        // The next session at any hour (SHOP: 11-03 BMO).
        for hour in [
            EarningsHour::Bmo,
            EarningsHour::During,
            EarningsHour::Amc,
            EarningsHour::Unknown,
        ] {
            assert!(in_window("2026-11-03", hour), "{hour:?}");
        }
        // The one after: before the open in, after the close out.
        assert!(in_window("2026-11-04", EarningsHour::Bmo));
        assert!(in_window("2026-11-04", EarningsHour::Unknown));
        assert!(!in_window("2026-11-04", EarningsHour::Amc));
        assert!(!in_window("2026-11-05", EarningsHour::Bmo));
        // Friday after the close reacts Monday: two sessions ahead of Thursday.
        let thursday = d("2026-11-05");
        let friday =
            reaction_sessions(&event("2026-11-06", EarningsHour::Amc), thursday, &weekdays)
                .expect("reaction");
        assert_eq!((friday.first, friday.last), (2, 2));
        assert!(friday.in_window(2));
        // A Saturday date reacts Monday at any hour.
        let saturday = reaction_sessions(
            &event("2026-11-07", EarningsHour::Unknown),
            thursday,
            &weekdays,
        )
        .expect("reaction");
        assert_eq!((saturday.first, saturday.last), (2, 2));
        // A past event.
        let past = reaction_sessions(&event("2026-10-29", EarningsHour::Amc), s0, &weekdays)
            .expect("reaction");
        assert!(past.passed());
        assert!(!past.in_window(2));
    }

    /// SHOP 11-02 12:47 ET: refused without an AI verdict; 11-03 (the event's session) lifted.
    #[test]
    fn shop_is_refused_the_session_before_and_admitted_after() {
        let f = file(
            "SHOP",
            "2026-11-02",
            vec![event("2026-11-03", EarningsHour::Bmo)],
        );
        let before = at(&f, "SHOP", "2026-11-02");
        assert!(
            matches!(before, EarningsAhead::InWindow { .. }),
            "{before:?}"
        );
        assert_eq!(
            admission(Some(&reading(before, true, false)), None),
            EarningsGate::Refused { view: None }
        );
        let after = at(&f, "SHOP", "2026-11-03");
        assert!(
            matches!(
                after,
                EarningsAhead::Unknown { .. } | EarningsAhead::Clear { .. }
            ),
            "{after:?}"
        );
        assert!(!admission(Some(&reading(after, true, false)), None).refuses());
    }

    /// The exception off (default): every entry in the window is refused, the AI's view kept;
    /// on: only a final `UP` at `MID` or more admits.
    #[test]
    fn the_ai_exception_is_off_by_default_and_on_admits_only_up_at_mid() {
        assert!(!EarningsPolicy::default().ai_exception);
        let f = file(
            "SHOP",
            "2026-11-02",
            vec![event("2026-11-03", EarningsHour::Bmo)],
        );
        let known = at(&f, "SHOP", "2026-11-02");
        let up_mid = view(EarningsReaction::Up, EarningsConfidence::Mid);
        assert_eq!(
            admission(
                Some(&reading(known.clone(), true, false)),
                Some(Some(&up_mid))
            ),
            EarningsGate::Refused {
                view: Some(up_mid.clone())
            }
        );
        let on = reading(known, true, true);
        assert!(matches!(
            admission(Some(&on), Some(Some(&up_mid))),
            EarningsGate::AdmittedByAi { .. }
        ));
        let up_low = view(EarningsReaction::Up, EarningsConfidence::Low);
        assert!(matches!(
            admission(Some(&on), Some(Some(&up_low))),
            EarningsGate::Deferred { .. }
        ));
        let unsure = view(EarningsReaction::Unsure, EarningsConfidence::High);
        assert!(matches!(
            admission(Some(&on), Some(Some(&unsure))),
            EarningsGate::Deferred { .. }
        ));
        assert_eq!(
            admission(Some(&on), Some(None)),
            EarningsGate::Deferred { view: None }
        );
        // No final verdict: refused.
        assert_eq!(
            admission(Some(&on), None),
            EarningsGate::Refused { view: None }
        );
    }

    /// Neither market gates by default (정민님 11-04: stated and recorded only): in the window
    /// it goes on, stated.
    #[test]
    fn an_ungated_market_goes_on_stated() {
        let policy = EarningsPolicy::default();
        assert!(!policy.gates("US"));
        assert!(!policy.gates("KR"));
        let mut ir = event("2026-11-03", EarningsHour::During);
        ir.source = EarningsSource::DartIr;
        let f = file("005930", "2026-11-02", vec![ir]);
        let known = at(&f, "005930", "2026-11-02");
        assert!(matches!(known, EarningsAhead::InWindow { .. }), "{known:?}");
        assert_eq!(
            admission(Some(&reading(known.clone(), false, false)), None),
            EarningsGate::Ungated
        );
        assert!(admission(Some(&reading(known, true, false)), None).refuses());
    }

    #[test]
    fn outside_the_window_and_unknown_dates_go_on_stated() {
        let far = file(
            "SHOP",
            "2026-11-02",
            vec![event("2027-02-09", EarningsHour::Amc)],
        );
        let clear = at(&far, "SHOP", "2026-11-02");
        assert!(
            matches!(clear, EarningsAhead::Clear { next: Some(_) }),
            "{clear:?}"
        );
        assert_eq!(
            admission(Some(&reading(clear, true, false)), None),
            EarningsGate::Clear
        );
        // No file, a name the source does not cover, a stale read.
        for unknown in [
            ahead(None, "SHOP", d("2026-11-02"), d("2026-11-02"), 2, &weekdays),
            at(&far, "AAPL", "2026-11-02"),
            at(&far, "SHOP", "2026-11-20"),
        ] {
            assert!(
                matches!(unknown, EarningsAhead::Unknown { .. }),
                "{unknown:?}"
            );
            assert!(matches!(
                admission(Some(&reading(unknown, true, false)), None),
                EarningsGate::Missing { .. }
            ));
        }
        assert!(matches!(
            admission(None, None),
            EarningsGate::Missing { .. }
        ));
        // An estimate only (a KR deadline) never gates.
        let mut estimated = event("2026-11-03", EarningsHour::Unknown);
        estimated.estimated = true;
        estimated.source = EarningsSource::KrPeriodicDeadline;
        let only = file("005930", "2026-11-02", vec![estimated]);
        let read = at(&only, "005930", "2026-11-02");
        assert!(
            matches!(
                &read,
                EarningsAhead::Unknown { cause, estimate: Some(_) } if cause == "EARNINGS_ESTIMATED_ONLY"
            ),
            "{read:?}"
        );
        // A stale read that still states an event in the window refuses.
        let stale = file(
            "SHOP",
            "2026-10-01",
            vec![event("2026-11-03", EarningsHour::Bmo)],
        );
        let read = at(&stale, "SHOP", "2026-11-02");
        assert!(
            matches!(read, EarningsAhead::InWindow { stale: true, .. }),
            "{read:?}"
        );
    }

    #[test]
    fn kr_ir_times_and_finnhub_hours_place_the_hour() {
        assert_eq!(EarningsHour::of_kst_time(Some("08:30")), EarningsHour::Bmo);
        assert_eq!(
            EarningsHour::of_kst_time(Some("10:00")),
            EarningsHour::During
        );
        assert_eq!(EarningsHour::of_kst_time(Some("16:00")), EarningsHour::Amc);
        assert_eq!(EarningsHour::of_kst_time(None), EarningsHour::Unknown);
        assert_eq!(EarningsHour::of_finnhub("dmh"), EarningsHour::During);
        assert_eq!(EarningsHour::of_finnhub(""), EarningsHour::Unknown);
    }

    #[test]
    fn a_file_round_trips_and_a_bad_one_is_refused() {
        let f = file(
            "SHOP",
            "2026-11-02",
            vec![event("2026-11-03", EarningsHour::Bmo)],
        );
        let text = serde_json::to_string(&f).expect("json");
        assert_eq!(EarningsFile::parse(&text).expect("parses"), f);
        let mut other = f.clone();
        other.schema = "earnings_events.v0".to_owned();
        assert!(EarningsFile::parse(&serde_json::to_string(&other).expect("json")).is_err());
        let up = view(EarningsReaction::Up, EarningsConfidence::Mid);
        assert_eq!(up.words(), "expect=BEAT reaction=UP conf=MID");
    }
}
