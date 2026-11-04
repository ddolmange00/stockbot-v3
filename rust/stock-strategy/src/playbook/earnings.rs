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
//! day, the results among its purposes), the 잠정실적 receipts themselves
//! ([`EarningsSource::DartPreliminary`]) and, failing those, the issuer's own 잠정실적 pattern
//! (the past quarters' receipt days after the quarter's end, [`EarningsSource::KrPreliminaryPattern`]
//! — estimated, but standing for the reaction day: [`EarningsEvent::reaction_proxy`]) and the
//! periodic-report pattern or deadline, marked [`EarningsEvent::estimated`] — a filing deadline is
//! not the day the market reacts, so a periodic estimate never gates (it is shown as what it is).
//!
//! # The past reactions ([`PastReaction`], [`InstrumentEarnings::reaction_risk`])
//!
//! Each instrument's last earnings reactions on the back-adjusted daily view (the lead's 11-03
//! definition, OVERHAUL-1103 O-17b): the US 8-K Item 2.02 filings (accepted before 09:30 ET = before
//! the open, before 16:00 = during, else after the close), the KR 잠정실적 receipts (DART states the
//! day only: the session on or after it and the next); the reaction in ATR14 of the session before
//! ([`reaction_gap`]). How many of the last four moved [`GAP_DOWN_ATR`] or less is a risk fact (US:
//! the measured chance of a −1.5 ATR gap next, [`US_P_BIG_GAP_DOWN_PCT`]) — never a gate by itself.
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
//! # The admission ([`admission`]) — one rule, both markets
//!
//! 정민님 2026-11-04 09:0x ("실적 예상해서 … 예상 실적이 안좋게 나올거같으면 막던가 … 왜 또 국장미장 설정
//! 다르게 해뒀냐"): the gate is the same in KR and the US ([`EarningsPolicy::gate`], on by default),
//! and what it blocks is a bad expectation, not the event:
//!
//! | what is known | the new entry |
//! |---|---|
//! | no event in the window | goes on (an event known further out is stated on the capital link) |
//! | an event in the window, the AI's review of the setup `FINAL` with an [`EarningsView`] that is not bad (`BEAT` · `INLINE` · `UNSURE`, and no `DOWN` reaction at `MID` or more) | goes on, the view stated |
//! | an event in the window, the AI `FINAL` with a bad view ([`EarningsView::bad`]: `MISS`, or a `DOWN` reaction at `MID` or more) | refused [`AI_EARNINGS_DEFER`] (the AI's own verdict narrows to a watch — AGENTS §3) |
//! | an event in the window, no AI earnings view (no verdict — an intraday candidate, the SHOP path — or a final review whose view the checker dropped) | refused [`GATE_EARNINGS_AHEAD`]: deferred, judged again once the event has traded |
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
    /// A 잠정실적(공정공시) receipt itself (KR: the results were published that day).
    DartPreliminary,
    /// The issuer's 잠정실적 pattern: the past quarters' receipt days after the quarter's end (KR,
    /// estimated, a reaction proxy).
    KrPreliminaryPattern,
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
            EarningsSource::DartPreliminary => "DART_PRELIMINARY",
            EarningsSource::KrPreliminaryPattern => "KR_PRELIMINARY_PATTERN",
        }
    }

    /// The desk's words for the date's basis.
    #[must_use]
    pub const fn ko(self) -> &'static str {
        match self {
            EarningsSource::FinnhubCalendar => "발표 확정",
            EarningsSource::DartIr => "IR 공시",
            EarningsSource::KrPeriodicPattern => "정기보고서 패턴 추정",
            EarningsSource::KrPeriodicDeadline => "정기보고서 기한 추정",
            EarningsSource::DartPreliminary => "잠정실적 공시",
            EarningsSource::KrPreliminaryPattern => "잠정실적 패턴 추정",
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
    /// The date is an estimate (a pattern or a deadline), not an announced day: it gates only as a
    /// [`EarningsEvent::reaction_proxy`].
    pub estimated: bool,
    /// The estimate stands for the reaction day (the KR 잠정실적 pattern): the window reads it as
    /// an announced day (OVERHAUL-1103 O-17b — one rule in both markets); a periodic-report estimate
    /// is not one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reaction_proxy: bool,
    /// The pattern's earliest day (the past quarters' fewest days after the quarter's end).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_from: Option<NaiveDate>,
    /// The pattern's latest day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_to: Option<NaiveDate>,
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

impl EarningsEvent {
    /// Whether the window reads it: an announced day, or an estimate standing for the reaction day.
    #[must_use]
    pub const fn reacts(&self) -> bool {
        !self.estimated || self.reaction_proxy
    }
}

/// How many past reactions the risk fact reads (the newest measured ones).
pub const REACTION_LOOKBACK: usize = 4;

/// A reaction at or under this many ATR is a gap-down (the lead's 11-03 measurement).
pub const GAP_DOWN_ATR: f64 = -1.0;

/// The US chance, percent, that the next reaction is −1.5 ATR or less, by how many of the last four
/// were [`GAP_DOWN_ATR`] or less (0 … 4) — the lead's measurement 2026-11-03 (scratch
/// `research/gap1103/earnings` RESULTS Q4: 8-K Item 2.02 events 2016-06 … 2026-11 of liquid covered
/// names with four earlier reactions, n 19,119 / 15,724 / 7,404 / 1,952 / 219; all events 14.8 %).
/// A fact for the reader, not a gate. KR has no such row: 1,170 events, every bucket's interval
/// overlaps.
pub const US_P_BIG_GAP_DOWN_PCT: [f64; 5] = [10.5, 16.8, 20.8, 23.7, 23.3];

/// A move a session cannot make on its own (a split the view did not explain): the reaction is not
/// measured — the measurement's guard (US 50 %, KR 30.5 % past the ±30 % price limit).
#[must_use]
pub const fn reaction_guard(market: &str) -> f64 {
    if matches!(market.as_bytes(), b"KR") {
        0.305
    } else {
        0.5
    }
}

/// One past earnings event's reaction (module doc, "The past reactions").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PastReaction {
    /// The filing's day (US: the 8-K's acceptance day in New York; KR: the 잠정실적 receipt day).
    pub filed: NaiveDate,
    /// When in the day (US by the acceptance; KR `UNKNOWN` — DART states the day only).
    pub hour: EarningsHour,
    /// The reaction session (the first one the result traded in), when the bars place it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<NaiveDate>,
    /// The reaction in ATR14 of the session before ([`reaction_gap`]), when measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_atr: Option<f64>,
    /// Why it is not measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unmeasured: Option<String>,
}

/// The past reactions' risk fact ([`InstrumentEarnings::reaction_risk`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ReactionRisk {
    /// How many of the measured ones moved [`GAP_DOWN_ATR`] or less.
    pub gap_downs: u32,
    /// How many were measured (at most [`REACTION_LOOKBACK`]).
    pub measured: u32,
    /// The US measured chance of a −1.5 ATR gap next ([`US_P_BIG_GAP_DOWN_PCT`]), with four measured.
    pub p_big_gap_down_pct: Option<f64>,
    /// The measured reactions, newest first, in ATR.
    pub gaps: Vec<(NaiveDate, f64)>,
}

impl ReactionRisk {
    /// The desk's and the bundle's words.
    #[must_use]
    pub fn words(&self) -> String {
        let gaps: Vec<String> = self
            .gaps
            .iter()
            .map(|(day, gap)| format!("{} {gap:+.2}", day.format("%Y-%m-%d")))
            .collect();
        let chance = self.p_big_gap_down_pct.map_or_else(
            || {
                if self.measured < REACTION_LOOKBACK as u32 {
                    format!(" · 측정 {}번뿐이라 확률 없음", self.measured)
                } else {
                    " · 이 시장 측정 표본으로는 확률 없음".to_owned()
                }
            },
            |p| format!(" · 측정상 다음 반응 −1.5 ATR 이하 확률 {p:.1} %"),
        );
        format!(
            "지난 실적 반응 {}번 중 −1 ATR 이하 {}번{chance} (반응 ATR: {})",
            self.measured,
            self.gap_downs,
            gaps.join(", ")
        )
    }
}

/// The reaction of a past event filed on `filed` at `hour` on one instrument's daily `bars` (days
/// ascending; open · high · low · close; `cuts` = the sessions after a break the back-adjusted view
/// could not explain), the lead's 11-03 definition: the reaction session `r` = the first session on
/// or after the filing's day (after it for `AMC`), at most five days later; ATR14 = the mean true
/// range of the 14 sessions to `r − 1`; the reaction = `(O_r − C_{r−1}) / ATR` (a `DURING` filing:
/// `C_r`), or with `two_day` (KR — the receipt's day only) `(C_{r+1} − C_{r−1}) / ATR`. A window
/// with a cut or a move past `guard` is not measured (`Err` = why).
///
/// # Errors
///
/// Why the reaction is not measured (a code and words).
#[allow(clippy::too_many_arguments)]
pub fn reaction_gap(
    days: &[NaiveDate],
    ohlc: (&[f64], &[f64], &[f64], &[f64]),
    cuts: &std::collections::BTreeSet<NaiveDate>,
    filed: NaiveDate,
    hour: EarningsHour,
    two_day: bool,
    guard: f64,
) -> Result<(NaiveDate, f64), String> {
    let (open, high, low, close) = ohlc;
    let j = if hour == EarningsHour::Amc {
        days.partition_point(|day| *day <= filed)
    } else {
        days.partition_point(|day| *day < filed)
    };
    let Some(&session) = days.get(j) else {
        return Err("REACTION_NOT_TRADED 반응 세션 일봉이 아직 없음".to_owned());
    };
    if (session - filed).num_days() > 5 {
        return Err(format!(
            "REACTION_SESSION_GAP 공시 {filed} 뒤 첫 일봉이 {session} — 5일 넘게 떨어짐"
        ));
    }
    let end = if two_day { j + 1 } else { j };
    if end >= days.len() {
        return Err("REACTION_NOT_TRADED 반응 둘째 세션 일봉이 아직 없음".to_owned());
    }
    if j < 15 {
        return Err("REACTION_HISTORY_SHORT 반응 전 일봉이 15개 미만 (ATR14)".to_owned());
    }
    let i = j - 1;
    for t in (i - 13)..=end {
        if cuts.contains(&days[t]) {
            return Err(format!(
                "REACTION_ADJUST_CUT {} 에 수정주가가 설명하지 못한 단절",
                days[t]
            ));
        }
        let prior = close[t - 1];
        if !(prior.is_finite() && prior > 0.0) {
            return Err(format!("REACTION_BAR_INVALID {} 전일 종가 없음", days[t]));
        }
        let moved = (close[t] / prior - 1.0)
            .abs()
            .max((open[t] / prior - 1.0).abs());
        if !moved.is_finite() || moved > guard {
            return Err(format!(
                "REACTION_GUARD {} 하루 {:.0} % 움직임 — 가격 기준이 바뀐 날로 보고 재지 않음",
                days[t],
                moved * 100.0
            ));
        }
    }
    let true_range = |t: usize| high[t].max(close[t - 1]) - low[t].min(close[t - 1]);
    #[allow(clippy::cast_precision_loss)]
    let atr = ((i - 13)..=i).map(true_range).sum::<f64>() / 14.0;
    if !(atr.is_finite() && atr > 0.0) {
        return Err("REACTION_ATR_ZERO ATR14 가 0".to_owned());
    }
    let to = if two_day {
        close[j + 1]
    } else if hour == EarningsHour::During {
        close[j]
    } else {
        open[j]
    };
    let gap = (to - close[i]) / atr;
    if gap.is_finite() {
        Ok((session, gap))
    } else {
        Err("REACTION_BAR_INVALID 반응 값이 수가 아님".to_owned())
    }
}

/// The hour class of a US 8-K accepted at `minutes` after New York midnight (the measurement's:
/// before 09:30 = before the open, before 16:00 = during, else after the close).
#[must_use]
pub const fn us_filing_hour(minutes: u32) -> EarningsHour {
    if minutes < 9 * 60 + 30 {
        EarningsHour::Bmo
    } else if minutes < 16 * 60 {
        EarningsHour::During
    } else {
        EarningsHour::Amc
    }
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
    /// The past events' reactions, newest first (module doc, "The past reactions"; OVERHAUL-1103
    /// O-17b): the newest [`REACTION_LOOKBACK`] measured, with the unmeasured among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<PastReaction>,
    /// Why there are no reactions, when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions_blank: Option<String>,
    /// The 20-session close change before the file's production, percent (the rule's pre-event
    /// move, [`RuleExpectation`]), and the session it ends on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_20d: Option<(NaiveDate, f64)>,
}

impl InstrumentEarnings {
    /// The past reactions' risk fact of the instrument in `market` (`None` = none measured).
    #[must_use]
    pub fn reaction_risk(&self, market: &str) -> Option<ReactionRisk> {
        let gaps: Vec<(NaiveDate, f64)> = self
            .reactions
            .iter()
            .filter_map(|reaction| Some((reaction.session?, reaction.gap_atr?)))
            .take(REACTION_LOOKBACK)
            .collect();
        if gaps.is_empty() {
            return None;
        }
        let gap_downs = gaps.iter().filter(|(_, gap)| *gap <= GAP_DOWN_ATR).count();
        let measured = u32::try_from(gaps.len()).unwrap_or(u32::MAX);
        let gap_downs = u32::try_from(gap_downs).unwrap_or(u32::MAX);
        Some(ReactionRisk {
            gap_downs,
            measured,
            p_big_gap_down_pct: (market == "US" && gaps.len() == REACTION_LOOKBACK)
                .then(|| US_P_BIG_GAP_DOWN_PCT.get(gap_downs as usize).copied())
                .flatten(),
            gaps,
        })
    }

    /// The consensus EPS change, percent, from the newest stored read at least `days` before the
    /// latest one to the latest (`None` = no such read, or a zero base).
    #[must_use]
    pub fn eps_revision_pct(&self, days: i64) -> Option<(NaiveDate, f64)> {
        let last = self.revisions.last()?;
        let base = self
            .revisions
            .iter()
            .rev()
            .find(|read| (last.read_day - read.read_day).num_days() >= days)?;
        let (a, b) = (base.eps_estimate?, last.eps_estimate?);
        (a.abs() > f64::EPSILON).then(|| (base.read_day, (b - a) / a.abs() * 100.0))
    }

    /// The reported quarters' beat count, the quarters with a surprise, and the mean surprise %.
    #[must_use]
    pub fn surprise_record(&self) -> Option<(usize, usize, f64)> {
        let surprises: Vec<f64> = self
            .reported
            .iter()
            .filter_map(|quarter| quarter.surprise_pct)
            .collect();
        if surprises.is_empty() {
            return None;
        }
        let beats = surprises.iter().filter(|s| **s > 0.0).count();
        #[allow(clippy::cast_precision_loss)]
        let mean = surprises.iter().sum::<f64>() / surprises.len() as f64;
        Some((beats, surprises.len(), mean))
    }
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
    /// The past reactions' sources (O-17b: the filings and the bars read for them), apart from
    /// [`EarningsFile::sources`] — a name's date never reads as unknown because its bars did not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reaction_sources: Vec<SourceState>,
    /// The same industry's results this season (O-17b, 정민님 11-04: "같은 업종 이번 시즌 결과"),
    /// a fact for the reader, never a gate ([`sector_season`]).
    #[serde(default, skip_serializing_if = "SectorSeasons::is_empty")]
    pub sector_seasons: SectorSeasons,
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
                "earnings=IN_WINDOW date={} hour={} source={} sessions={}..{} window={window} read={read_day}{}{}",
                event.date,
                event.hour.code(),
                event.source.code(),
                reaction.first,
                reaction.last,
                if *stale { " stale=1" } else { "" },
                if event.estimated { " estimated=1" } else { "" }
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
        .filter(|event| event.reacts())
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
                .filter(|event| event.reacts())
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
        .filter(|event| !event.reacts())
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
    /// Whether it is a bad expectation (정민님 11-04 "예상 실적이 안좋게 나올거같으면 막던가"): a
    /// `MISS`, or a `DOWN` reaction at confidence `MID` or more — the entry is deferred
    /// ([`AI_EARNINGS_DEFER`]). Anything else (`BEAT` · `INLINE` · `UNSURE`) goes on, stated.
    #[must_use]
    pub fn bad(&self) -> bool {
        self.expect == EarningsExpect::Miss
            || (self.reaction == EarningsReaction::Down
                && self.confidence >= EarningsConfidence::Mid)
    }

    /// The desk's and the reason's Korean words (`예상 하회 · 반응 하락 · 확신 중간`).
    #[must_use]
    pub fn ko(&self) -> String {
        let expect = match self.expect {
            EarningsExpect::Beat => "예상 상회",
            EarningsExpect::Inline => "예상 부합",
            EarningsExpect::Miss => "예상 하회",
            EarningsExpect::Unsure => "예상 판단 못 함",
        };
        let reaction = match self.reaction {
            EarningsReaction::Up => "반응 상승",
            EarningsReaction::Flat => "반응 보합",
            EarningsReaction::Down => "반응 하락",
            EarningsReaction::Unsure => "반응 판단 못 함",
        };
        let confidence = match self.confidence {
            EarningsConfidence::Low => "확신 낮음",
            EarningsConfidence::Mid => "확신 중간",
            EarningsConfidence::High => "확신 높음",
        };
        format!("{expect} · {reaction} · {confidence}")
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

/// One name of an industry that reported this season: its filing day, its reaction in ATR
/// ([`reaction_gap`], the same one or two sessions as the past reactions) and, in the US, the
/// stored `/stock/earnings` surprise of that report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeasonPeer {
    /// The runner's instrument id.
    pub symbol: String,
    /// The filing day (US 8-K 2.02 · KR 잠정실적 receipt).
    pub filed: NaiveDate,
    /// The reaction in ATR14.
    pub gap_atr: f64,
    /// The EPS surprise in percent of the consensus (US, a read made after the report), when
    /// stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surprise_pct: Option<f64>,
}

/// This season's industry table of a market's file (OVERHAUL-1103 O-17b): each instrument's
/// industry (US: the SEC SIC major group of the filer's latest read; KR: the KIS 업종 middle class,
/// else large — the runner's own sector) and, by industry, the names that reported since the
/// season's start (the day after the last quarter's end) with a measured reaction.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SectorSeasons {
    /// The season's first day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season_from: Option<NaiveDate>,
    /// What the industry is (`SIC 2-digit major group` · `KIS 업종`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
    /// Each instrument's industry label.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sector_of: BTreeMap<String, String>,
    /// The industry's reporters this season, by label.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub peers: BTreeMap<String, Vec<SeasonPeer>>,
    /// Why the table is empty, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blank: Option<String>,
}

impl SectorSeasons {
    /// Nothing stated (the serde skip).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.season_from.is_none() && self.sector_of.is_empty() && self.blank.is_none()
    }
}

/// An instrument's industry this season, the instrument itself left out ([`sector_season`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SectorSeasonRead {
    /// The industry's label.
    pub sector: String,
    /// The season's first day.
    pub season_from: NaiveDate,
    /// How many others reported with a measured reaction.
    pub reported: usize,
    /// Their mean reaction in ATR (`None` = none reported).
    pub mean_gap_atr: Option<f64>,
    /// How many moved −1 ATR or less.
    pub down: usize,
    /// How many moved +1 ATR or more.
    pub up: usize,
    /// How many had a surprise stated, how many of them beat, and the mean surprise (US).
    pub surprises: Option<(usize, usize, f64)>,
    /// The latest reporters, newest first (at most five).
    pub latest: Vec<SeasonPeer>,
}

impl SectorSeasonRead {
    /// The bundle's and the desk's words.
    #[must_use]
    pub fn words(&self) -> String {
        if self.reported == 0 {
            return format!(
                "같은 업종({}) 이번 시즌({}부터) 발표한 다른 종목 없음",
                self.sector, self.season_from
            );
        }
        let surprise = self.surprises.map_or_else(
            || " · 서프라이즈 원천 없음".to_owned(),
            |(n, beats, mean)| format!(" · 서프라이즈 {n}곳 중 상회 {beats} · 평균 {mean:+.1} %"),
        );
        let latest: Vec<String> = self
            .latest
            .iter()
            .map(|peer| format!("{} {} {:+.2}", peer.symbol, peer.filed.format("%m-%d"), peer.gap_atr))
            .collect();
        format!(
            "같은 업종({}) 이번 시즌({}부터) {}곳 발표 · 반응 평균 {:+.2} ATR · −1 ATR 이하 {} · +1 ATR 이상 {}{surprise} (최근: {})",
            self.sector,
            self.season_from,
            self.reported,
            self.mean_gap_atr.unwrap_or(0.0),
            self.down,
            self.up,
            latest.join(", ")
        )
    }
}

/// `symbol`'s industry this season in `file` (O-17b): its industry's reporters other than itself.
/// `Err` = why there is none (no table, the instrument not classified).
///
/// # Errors
///
/// Why no industry season is stated, in words with a code.
pub fn sector_season(file: &EarningsFile, symbol: &str) -> Result<SectorSeasonRead, String> {
    let seasons = &file.sector_seasons;
    let Some(season_from) = seasons.season_from else {
        return Err(seasons.blank.clone().map_or_else(
            || "SECTOR_SEASON_NOT_BUILT 업종 시즌 표가 파일에 없음".to_owned(),
            |why| format!("SECTOR_SEASON_UNREAD {why}"),
        ));
    };
    let Some(sector) = seasons.sector_of.get(symbol) else {
        return Err("SECTOR_UNCLASSIFIED 이 종목의 업종 분류가 없음".to_owned());
    };
    let mut peers: Vec<&SeasonPeer> = seasons
        .peers
        .get(sector)
        .into_iter()
        .flatten()
        .filter(|peer| peer.symbol != symbol)
        .collect();
    peers.sort_by(|a, b| b.filed.cmp(&a.filed).then(a.symbol.cmp(&b.symbol)));
    let reported = peers.len();
    #[allow(clippy::cast_precision_loss)]
    let mean_gap_atr =
        (reported > 0).then(|| peers.iter().map(|peer| peer.gap_atr).sum::<f64>() / reported as f64);
    let surprised: Vec<f64> = peers.iter().filter_map(|peer| peer.surprise_pct).collect();
    #[allow(clippy::cast_precision_loss)]
    let surprises = (!surprised.is_empty()).then(|| {
        (
            surprised.len(),
            surprised.iter().filter(|s| **s > 0.0).count(),
            surprised.iter().sum::<f64>() / surprised.len() as f64,
        )
    });
    Ok(SectorSeasonRead {
        sector: sector.clone(),
        season_from,
        reported,
        mean_gap_atr,
        down: peers.iter().filter(|peer| peer.gap_atr <= GAP_DOWN_ATR).count(),
        up: peers.iter().filter(|peer| peer.gap_atr >= -GAP_DOWN_ATR).count(),
        surprises,
        latest: peers.iter().take(5).map(|peer| (*peer).clone()).collect(),
    })
}

/// The rule's pre-event move bound, percent (the events' bottom 20-session quintile: US −5.78 %,
/// KR −6.01 % — one bound for both markets; O-17b pre-registration 2026-11-04).
pub const RULE_WEAK_CHANGE_20D_PCT: f64 = -6.0;

/// The past gap-downs among the last four reactions at which the rule reads the event as weak.
pub const RULE_WEAK_GAP_DOWNS: u32 = 2;

/// The rule's own read of an event's expectation from the host's facts (OVERHAUL-1103 O-17b, 정민님
/// 11-04 item 3), the same value in the AI bundle, the desk and the runner: **weak** when, fixed
/// before the 11-04 measurement (scratch `research/gap1103/o17b/PREREG.md`), at least
/// [`RULE_WEAK_GAP_DOWNS`] of the last four measured reactions were gap-downs, or the 20-session
/// move before the production is [`RULE_WEAK_CHANGE_20D_PCT`] or less. A part not read is not weak
/// (the rule never refuses on an unknown). The consensus revision and the surprise record are
/// stated beside it (`reasons`) but are not in the verdict: their history is not stored, so they
/// could not be measured.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleExpectation {
    /// The verdict (`None` = neither part read).
    pub weak: Option<bool>,
    /// The parts, in words (each a fact with its value).
    pub reasons: Vec<String>,
}

impl RuleExpectation {
    /// The verdict's words (`약함` · `약하지 않음` · `판단 재료 없음`).
    #[must_use]
    pub fn verdict_ko(&self) -> &'static str {
        match self.weak {
            Some(true) => "규칙 기대치 약함",
            Some(false) => "규칙 기대치 약하지 않음",
            None => "규칙 기대치 판단 재료 없음",
        }
    }
}

/// The rule's expectation of `row` in `market` ([`RuleExpectation`]).
#[must_use]
pub fn rule_expectation(row: &InstrumentEarnings, market: &str) -> RuleExpectation {
    let mut reasons = Vec::new();
    let mut read = false;
    let mut weak = false;
    if let Some(risk) = row.reaction_risk(market) {
        read = true;
        if risk.gap_downs >= RULE_WEAK_GAP_DOWNS {
            weak = true;
        }
        reasons.push(risk.words());
    } else {
        reasons.push(row.reactions_blank.clone().map_or_else(
            || "지난 실적 반응 측정 없음".to_owned(),
            |why| format!("지난 실적 반응 없음 — {why}"),
        ));
    }
    match row.change_20d {
        Some((day, pct)) => {
            read = true;
            if pct <= RULE_WEAK_CHANGE_20D_PCT {
                weak = true;
            }
            reasons.push(format!("발표 전 20세션 주가 {pct:+.1} % ({day} 종가까지)"));
        }
        None => reasons.push("발표 전 20세션 주가 변화 없음 (일봉 부족)".to_owned()),
    }
    for days in [7, 30] {
        if let Some((from, pct)) = row.eps_revision_pct(days) {
            reasons.push(format!(
                "EPS 컨센서스 {days}일 개정 {pct:+.1} % ({from} 읽기 대비)"
            ));
        }
    }
    if let Some((beats, quarters, mean)) = row.surprise_record() {
        reasons.push(format!(
            "최근 {quarters}분기 EPS 상회 {beats}번 · 평균 서프라이즈 {mean:+.1} %"
        ));
    }
    RuleExpectation {
        weak: read.then_some(weak),
        reasons,
    }
}

/// The deploy's earnings settings (`runner.earnings`, `stock-host` `shadow_config`; OVERHAUL-1103
/// O-17 · O-17b): the window, whether the gate is on — **one rule for both markets** (정민님
/// 2026-11-04 09:0x "왜 또 국장미장 설정 다르게 해뒀냐") — and whether the rule's own weak
/// expectation defers too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarningsPolicy {
    /// The window in sessions after the decision's (default [`DEFAULT_WINDOW_SESSIONS`]).
    pub window_sessions: u32,
    /// Whether an event in the window is judged (default on, both markets): a bad AI view defers
    /// ([`AI_EARNINGS_DEFER`]), no AI view defers ([`GATE_EARNINGS_AHEAD`]), any other view goes
    /// on ([`admission`]). 11-04 00:2x "막지 않고 표시·기록만" was about refusing every event
    /// (it costs +0.044R a plan on clean replays); 09:0x "예상이 나쁜 것만 막기" takes over.
    pub gate: bool,
    /// Whether the rule's weak expectation ([`RuleExpectation`]) defers too, whatever the AI said
    /// (default off — the 11-04 measurement, `#### 세부 — O-17b`).
    pub rule_hold: bool,
}

impl Default for EarningsPolicy {
    fn default() -> Self {
        EarningsPolicy {
            window_sessions: DEFAULT_WINDOW_SESSIONS,
            gate: true,
            rule_hold: false,
        }
    }
}

impl EarningsPolicy {
    /// Whether `market` (`KR` | `US`) gates — the same answer for both.
    #[must_use]
    pub fn gates(&self, market: &str) -> bool {
        matches!(market, "US" | "KR") && self.gate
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
    /// The rule's weak expectation's words when [`EarningsPolicy::rule_hold`] is on and the rule
    /// reads the event as weak (`None` otherwise).
    pub rule_weak: Option<String>,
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
    /// In the window with the gate off (`runner.earnings.gate = false`): goes on, stated.
    Ungated,
    /// In the window, the AI's final view is not a bad expectation: goes on, stated.
    AdmittedByAi {
        /// The view.
        view: EarningsView,
    },
    /// In the window, the AI's final view is a bad expectation ([`EarningsView::bad`]): refused
    /// [`AI_EARNINGS_DEFER`].
    Deferred {
        /// The view.
        view: EarningsView,
    },
    /// In the window and no AI earnings view (no verdict, or a final review without one), or the
    /// rule's weak expectation under `rule_hold`: refused [`GATE_EARNINGS_AHEAD`] — deferred, judged
    /// again once the event has traded.
    Refused {
        /// The AI's view, when its review is final with one (the rule held it).
        view: Option<EarningsView>,
        /// The rule's weak expectation's words, when the rule held it.
        rule: Option<String>,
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
/// `None` = no final verdict), the module doc's table — the same in both markets. A `WATCH` or
/// `REJECT` is refused before this gate (`GATE_AI_NOT_FINAL`).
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
        EarningsAhead::InWindow { .. } => match (final_view, &reading.rule_weak) {
            (Some(Some(view)), _) if view.bad() => EarningsGate::Deferred { view: view.clone() },
            (Some(Some(view)), Some(rule)) => EarningsGate::Refused {
                view: Some(view.clone()),
                rule: Some(rule.clone()),
            },
            (Some(Some(view)), None) => EarningsGate::AdmittedByAi { view: view.clone() },
            (_, rule) => EarningsGate::Refused {
                view: None,
                rule: rule.clone(),
            },
        },
    }
}

/// The desk's one line of an entry's earnings admission, the same words in both markets (정민님
/// 2026-11-04 item 5): `실적 D-2 · 예상 하회 · 반응 하락 · 확신 중간 (근거 …) → 진입 보류`,
/// `… 예상 부합 … → 진입`, `… AI 실적 판단 없음 → 진입 보류 (발표 반응 뒤 다시 판정)`; `None` = no event
/// in the window. `days` = the calendar days to the event.
#[must_use]
pub fn admission_words(gate: &EarningsGate, days: Option<i64>) -> Option<String> {
    let head = days.map_or_else(|| "실적 창 안".to_owned(), |days| format!("실적 D-{days}"));
    let reasons = |view: &EarningsView| {
        if view.reasons.is_empty() {
            String::new()
        } else {
            format!(" (근거 {})", view.reasons.join(", "))
        }
    };
    Some(match gate {
        EarningsGate::Clear | EarningsGate::Missing { .. } => return None,
        EarningsGate::Ungated => format!("{head} · 실적 관문 꺼짐 → 진입"),
        EarningsGate::AdmittedByAi { view } => {
            format!("{head} · {}{} → 진입", view.ko(), reasons(view))
        }
        EarningsGate::Deferred { view } => {
            format!("{head} · {}{} → 진입 보류", view.ko(), reasons(view))
        }
        EarningsGate::Refused { view, rule } => match (view, rule) {
            (_, Some(rule)) => format!("{head} · 규칙 기대치 약함 ({rule}) → 진입 보류"),
            (Some(view), None) => format!("{head} · {} → 진입 보류", view.ko()),
            (None, None) => {
                format!("{head} · AI 실적 판단 없음 → 진입 보류 (발표 반응 뒤 다시 판정)")
            }
        },
    })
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
            reaction_proxy: false,
            window_from: None,
            window_to: None,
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
                reactions: vec![],
                reactions_blank: None,
                change_20d: None,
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
            reaction_sources: vec![],
            sector_seasons: SectorSeasons::default(),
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

    fn reading(ahead: EarningsAhead, gated: bool) -> EarningsReading {
        EarningsReading {
            ahead,
            gated,
            rule_weak: None,
        }
    }

    fn view(reaction: EarningsReaction, confidence: EarningsConfidence) -> EarningsView {
        expected(EarningsExpect::Beat, reaction, confidence)
    }

    fn expected(
        expect: EarningsExpect,
        reaction: EarningsReaction,
        confidence: EarningsConfidence,
    ) -> EarningsView {
        EarningsView {
            expect,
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
            admission(Some(&reading(before, true)), None),
            EarningsGate::Refused {
                view: None,
                rule: None
            }
        );
        let after = at(&f, "SHOP", "2026-11-03");
        assert!(
            matches!(
                after,
                EarningsAhead::Unknown { .. } | EarningsAhead::Clear { .. }
            ),
            "{after:?}"
        );
        assert!(!admission(Some(&reading(after, true)), None).refuses());
    }

    /// 정민님 11-04 09:0x: only a bad expectation defers — `MISS`, or `DOWN` at `MID` or more;
    /// `BEAT` · `INLINE` · `UNSURE` (and `DOWN` at `LOW`) go on; no AI earnings view defers.
    #[test]
    fn only_a_bad_ai_expectation_defers_and_no_view_holds() {
        let f = file(
            "SHOP",
            "2026-11-02",
            vec![event("2026-11-03", EarningsHour::Bmo)],
        );
        let gated = reading(at(&f, "SHOP", "2026-11-02"), true);
        use EarningsConfidence::{High, Low, Mid};
        use EarningsExpect::{Beat, Inline, Miss, Unsure};
        use EarningsReaction::{Down, Flat, Up};
        for (expect, reaction, confidence) in [
            (Beat, Up, Mid),
            (Inline, Flat, High),
            (Unsure, EarningsReaction::Unsure, Low),
            (Beat, Down, Low),
            (Inline, Up, Low),
        ] {
            let view = expected(expect, reaction, confidence);
            assert!(!view.bad(), "{view:?}");
            assert_eq!(
                admission(Some(&gated), Some(Some(&view))),
                EarningsGate::AdmittedByAi { view: view.clone() }
            );
        }
        for (expect, reaction, confidence) in [
            (Miss, Up, Low),
            (Miss, Flat, High),
            (Beat, Down, Mid),
            (Unsure, Down, High),
        ] {
            let view = expected(expect, reaction, confidence);
            assert!(view.bad(), "{view:?}");
            assert_eq!(
                admission(Some(&gated), Some(Some(&view))),
                EarningsGate::Deferred { view: view.clone() }
            );
        }
        // A final review whose view the checker dropped, and no verdict at all: held.
        for none in [Some(None), None] {
            assert_eq!(
                admission(Some(&gated), none),
                EarningsGate::Refused {
                    view: None,
                    rule: None
                }
            );
        }
        // The rule's weak expectation under `rule_hold` holds even a good view.
        let mut ruled = gated.clone();
        ruled.rule_weak = Some("지난 4번 중 −1 ATR 이하 2번".to_owned());
        let good = view(Up, Mid);
        assert!(matches!(
            admission(Some(&ruled), Some(Some(&good))),
            EarningsGate::Refused { rule: Some(_), .. }
        ));
        // The desk's line, the same words in both markets.
        let miss = expected(Miss, Down, Mid);
        let words = admission_words(&admission(Some(&gated), Some(Some(&miss))), Some(2))
            .expect("in the window");
        assert_eq!(
            words,
            "실적 D-2 · 예상 하회 · 반응 하락 · 확신 중간 (근거 ERN-NEXT) → 진입 보류"
        );
        let beat = expected(Beat, Up, Mid);
        assert!(
            admission_words(&admission(Some(&gated), Some(Some(&beat))), Some(1))
                .expect("words")
                .ends_with("→ 진입")
        );
        assert!(
            admission_words(&admission(Some(&gated), None), Some(1))
                .expect("words")
                .contains("AI 실적 판단 없음 → 진입 보류")
        );
    }

    /// One rule for both markets (정민님 11-04 09:0x): the gate is on by default in KR and the US
    /// alike, the rule hold off (the 11-04 measurement); off, an event in the window goes on.
    #[test]
    fn both_markets_gate_alike_by_default() {
        let policy = EarningsPolicy::default();
        assert!(policy.gates("US") && policy.gates("KR"));
        assert!(!policy.rule_hold);
        let mut ir = event("2026-11-03", EarningsHour::During);
        ir.source = EarningsSource::DartIr;
        let f = file("005930", "2026-11-02", vec![ir]);
        let known = at(&f, "005930", "2026-11-02");
        assert!(matches!(known, EarningsAhead::InWindow { .. }), "{known:?}");
        assert_eq!(
            admission(Some(&reading(known.clone(), false)), None),
            EarningsGate::Ungated
        );
        assert!(admission(Some(&reading(known, true)), None).refuses());
    }

    /// A KR 잠정실적 pattern estimate stands for the reaction day: in the window it is judged as
    /// an announced day (the AI view decides); a periodic-report estimate is not.
    #[test]
    fn a_preliminary_pattern_estimate_is_judged_and_a_periodic_one_is_not() {
        let mut proxy = event("2026-11-03", EarningsHour::Unknown);
        proxy.source = EarningsSource::KrPreliminaryPattern;
        proxy.estimated = true;
        proxy.reaction_proxy = true;
        let f = file("000660", "2026-11-02", vec![proxy]);
        let read = at(&f, "000660", "2026-11-02");
        assert!(
            matches!(&read, EarningsAhead::InWindow { event, .. } if event.estimated),
            "{read:?}"
        );
        assert!(read.words().contains("estimated=1"));
        assert!(admission(Some(&reading(read, true)), None).refuses());
        let mut periodic = event("2026-11-03", EarningsHour::Unknown);
        periodic.source = EarningsSource::KrPeriodicPattern;
        periodic.estimated = true;
        let f = file("000660", "2026-11-02", vec![periodic]);
        assert!(matches!(
            at(&f, "000660", "2026-11-02"),
            EarningsAhead::Unknown { .. }
        ));
    }

    #[allow(clippy::type_complexity)]
    fn series(closes: &[f64]) -> (Vec<NaiveDate>, Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
        let start = d("2026-01-05");
        let days: Vec<NaiveDate> = (0..closes.len())
            .map(|i| start + chrono::Duration::days(i64::try_from(i).expect("i")))
            .collect();
        let open = closes.to_vec();
        let high: Vec<f64> = closes.iter().map(|c| c + 1.0).collect();
        let low: Vec<f64> = closes.iter().map(|c| c - 1.0).collect();
        (days, open, high, low, closes.to_vec())
    }

    /// The reaction: an `AMC` filing reacts the next session's open against the filing day's close,
    /// in ATR14 (here 2.0: high − low with flat closes); a `BMO` one the same day; KR two closes; a
    /// cut or a move past the guard is not measured; four reactions make the US chance.
    #[test]
    fn a_reaction_is_the_gap_in_atr_and_four_make_the_risk() {
        let mut closes = vec![100.0; 30];
        let (days, mut open, high, low, close) = series(&closes);
        open[20] = 96.0; // the reaction open: (96 − 100) / 2 = −2.0 ATR
        let ohlc = (&open[..], &high[..], &low[..], &close[..]);
        let none = std::collections::BTreeSet::new();
        let amc = reaction_gap(&days, ohlc, &none, days[19], EarningsHour::Amc, false, 0.5)
            .expect("measured");
        assert_eq!(amc.0, days[20]);
        assert!((amc.1 + 2.0).abs() < 1e-9, "{amc:?}");
        let bmo = reaction_gap(&days, ohlc, &none, days[20], EarningsHour::Bmo, false, 0.5)
            .expect("measured");
        assert!((bmo.1 + 2.0).abs() < 1e-9);
        closes[21] = 104.0;
        let (_, _, high2, low2, close2) = series(&closes);
        let kr = reaction_gap(
            &days,
            (&open[..], &high2[..], &low2[..], &close2[..]),
            &none,
            days[20],
            EarningsHour::Unknown,
            true,
            0.305,
        )
        .expect("measured");
        assert!((kr.1 - 2.0).abs() < 1e-9, "{kr:?}");
        let cut: std::collections::BTreeSet<NaiveDate> = [days[18]].into_iter().collect();
        assert!(
            reaction_gap(&days, ohlc, &cut, days[19], EarningsHour::Amc, false, 0.5)
                .expect_err("cut")
                .starts_with("REACTION_ADJUST_CUT")
        );
        assert!(
            reaction_gap(&days, ohlc, &none, days[19], EarningsHour::Amc, false, 0.03)
                .expect_err("guard")
                .starts_with("REACTION_GUARD")
        );
        assert!(
            reaction_gap(&days, ohlc, &none, days[29], EarningsHour::Amc, false, 0.5)
                .expect_err("not yet")
                .starts_with("REACTION_NOT_TRADED")
        );
        let mut f = file("SHOP", "2026-11-02", vec![]);
        let row = f.instruments.get_mut("SHOP").expect("row");
        for (i, gap) in [-2.0, 0.4, -1.0, 0.9, -3.0].iter().enumerate() {
            row.reactions.push(PastReaction {
                filed: d("2026-10-01") - chrono::Duration::days(90 * i64::try_from(i).expect("i")),
                hour: EarningsHour::Amc,
                session: Some(d("2026-10-02")),
                gap_atr: Some(*gap),
                unmeasured: None,
            });
        }
        let risk = row.reaction_risk("US").expect("risk");
        assert_eq!((risk.gap_downs, risk.measured), (2, 4));
        assert_eq!(risk.p_big_gap_down_pct, Some(20.8));
        assert!(
            row.reaction_risk("KR")
                .expect("kr")
                .p_big_gap_down_pct
                .is_none()
        );
        row.change_20d = Some((d("2026-10-30"), -7.5));
        let rule = rule_expectation(row, "US");
        assert_eq!(rule.weak, Some(true));
        assert_eq!(us_filing_hour(9 * 60 + 29), EarningsHour::Bmo);
        assert_eq!(us_filing_hour(16 * 60), EarningsHour::Amc);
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
            admission(Some(&reading(clear, true)), None),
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
                admission(Some(&reading(unknown, true)), None),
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

    /// O-17b: an instrument's industry this season leaves itself out; no table, or no
    /// industry, is said with a code; the words carry the count, the mean, the tails and the
    /// surprises.
    #[test]
    fn the_industry_season_leaves_the_name_out_and_says_why_when_absent() {
        let mut f = file("NVDA", "2026-11-02", vec![]);
        assert!(
            sector_season(&f, "NVDA")
                .expect_err("no table")
                .starts_with("SECTOR_SEASON_NOT_BUILT")
        );
        let peer = |symbol: &str, filed: &str, gap: f64, surprise: Option<f64>| SeasonPeer {
            symbol: symbol.to_owned(),
            filed: d(filed),
            gap_atr: gap,
            surprise_pct: surprise,
        };
        f.sector_seasons = SectorSeasons {
            season_from: Some(d("2026-10-01")),
            basis: Some("SIC 2-digit".to_owned()),
            sector_of: [("NVDA", "SIC 36"), ("AMD", "SIC 36"), ("INTC", "SIC 36")]
                .into_iter()
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
                .collect(),
            peers: [(
                "SIC 36".to_owned(),
                vec![
                    peer("AMD", "2026-11-03", -1.6, Some(-3.0)),
                    peer("INTC", "2026-10-23", 1.2, Some(12.0)),
                    peer("NVDA", "2026-08-27", 0.5, Some(4.0)),
                ],
            )]
            .into_iter()
            .collect(),
            blank: None,
        };
        let read = sector_season(&f, "NVDA").expect("a season");
        assert_eq!((read.reported, read.down, read.up), (2, 1, 1));
        assert!((read.mean_gap_atr.expect("mean") + 0.2).abs() < 1e-9);
        assert_eq!(read.surprises.map(|(n, beats, _)| (n, beats)), Some((2, 1)));
        assert_eq!(read.latest[0].symbol, "AMD");
        assert!(read.words().contains("2곳 발표"), "{}", read.words());
        assert!(
            sector_season(&f, "TSLA")
                .expect_err("not classified")
                .starts_with("SECTOR_UNCLASSIFIED")
        );
        let text = serde_json::to_string(&f).expect("json");
        assert_eq!(EarningsFile::parse(&text).expect("parses"), f);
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
