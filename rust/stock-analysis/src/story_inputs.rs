//! The story score's measured inputs (`plan/impl/FLOW-1018.md` §1-3, T1.3 · T4.5): for each of the
//! nine items of the §1-3 table, the raw, point-in-time numbers the runner's story table
//! (`stock-strategy::playbook::story`, T1.3) normalises into `f_i` and weighs — **not** `f_i`, not
//! the score `S`. Produced by `stock-analysis screen-inputs` (family `story`), published as features
//! set [`SET_STORY`] (KR and US). Information that is not the price only: the chart, the relative
//! strength and the sector heat stay the playbook score's.
//!
//! # Rows (`scrin_story__<field>`, instrument scope, `feature_version` [`FEATURE_VERSION`])
//!
//! `session` (QTY `YYYYMMDD`, the anchor — every other row of a run has its `ts_ns`) and `rule`
//! (QTY [`STORY_RULE_CODE`]); then per item, its values and, **when a value of the component is a
//! `MISSING` row**, a `<component>_cause` QTY row ([`STORY_CAUSES`]) naming why (the first missing
//! value's cause). A component with every value known has no cause row.
//!
//! | item | fields (kind, unit) | definition (PIT: received by the session) | KR source | US source |
//! |---|---|---|---|---|
//! | `earn_growth` | `eg_oi_yoy_pct` STAT % · `eg_rev_yoy_pct` STAT % · `eg_turnaround` QTY 1/0 · `eg_period` QTY `YYYYQ` · `eg_as_of` QTY `YYYYMMDD` · `eg_cause` | the newest three-month quarter or annual statement against the same period a year before, one currency; YoY = `(now / base − 1) × 100` over a positive base (a base ≤ 0: `BASE_NOT_POSITIVE`, `eg_turnaround` decides — loss to profit = 1); `eg_period` = fiscal year × 10 + quarter (4 = the annual statement) | `fundamental_periods` (DART) | same (SEC companyfacts) |
//! | `earn_surprise` | `es_surprise_pct` STAT % · `es_period_end` QTY · `es_as_of` QTY · `es_cause` | `(actual − estimate) / |estimate| × 100` of EPS — US: the newest reported quarter against its consensus; KR ([`kr_surprise`]): the newest annual statement against the KIS house estimate of that year made before its receipt (`ESTIMATE_HISTORY_SHORT` while the estimate history starts after the result — `kr_est` from 2026-10); a result more than [`SURPRISE_STALE_DAYS`] (US quarter end) or [`KR_SURPRISE_STALE_DAYS`] (KR receipt) old is `SURPRISE_STALE` | `consensus.v1` `ESTIMATE` (`kis_estimate_perform`) | `consensus.v1` `SURPRISE` (Finnhub) |
//! | `catalyst_filing` | `cf_severity` QTY · `cf_age` QTY sessions · `cf_count` QTY · `cf_as_of` QTY · `cf_cause` | the positive filings (`stock_strategy::disclosure::classify` severity > 0: 공급계약 +20 · 자기주식취득 +30 · 무상증자 +10; the US none — an 8-K 1.01 is recorded, not a positive, since `story-inputs.2026-10-29.1`) received in the last [`CATALYST_SESSIONS`] sessions; the strongest by severity × (5 − age) / 5, its age (0 = the session); 0 when a covering feed has none | DART titles + DS005 | `sec_filings.v1` (coverage: the filer's read, `SEC_*` causes) |
//! | `news_tone` | `ns_as_of` QTY (the newest complete read day) · `ns_good_3d` · `ns_bad_3d` · `ns_neutral_3d` QTY · `ns_tone_rule` QTY ([`crate::news_tone::RULE_CODE`]) · `ns_cause` — **US only** (KR: no row; the runner counts at the decision, [`kr_news_tone`]) | the headlines published on the [`NEWS_RECENT_DAYS`] completed days before the newest read, by tone ([`crate::news_tone`]: 호재 · 악재 · 중립 — a code word list, no item text kept, nothing to an LLM; [`news_tone`]), every one of the days counted ([`news_windows`]); KR items only about the company searched ([`crate::news_relevance`]). News by content, not by count (정민님 2026-10-18 저녁 ②): no count, count ratio (retired at `.3`) or 60-day base (retired at `2026-10-19.1`, G2 strategy M9) is a story input | **nothing stored** (G2-T4 2026-10-19, terms K1 2.3: a count or tone derived from a Naver item may not outlive its 21 days, and features rows are append-only and pinned by the trials that read them — lead (b)): the runner reads the held `company_news.v1` KR rows ([`held_news`]) and counts the decision's windows ([`kr_news_tone`], the same rule as the screen and `news_activity`); a replay reaching before the days the store holds whole is `NEWS_ITEMS_PAST_TERMS_WINDOW` | `company_news.v1` US items (Finnhub: personal use, no retention limit — the addendum's C2), the same windows, stored |
//! | `theme_lead` | `tl_themes` QTY · `tl_top_pct` STAT 0–1 · `tl_theme_ret20_pct` STAT % · `tl_weight_bp` QTY · `tl_as_of` QTY · `tl_cause` | the theme baskets that hold it (`crate::theme_baskets`), each basket's 20-session weighted return, ranked in the market: `tl_top_pct` = the share of themes above its best one (0 = the top theme); not held by any = `tl_themes` 0, `NOT_IN_THEME` | `kr_etf_holdings.v1` | N-PORT |
//! | `smart_money_flow` | KR `sm_net5_adv_pct` STAT % · `sm_net20_adv_pct` STAT % · `sm_streak` QTY · US `sm_13f_change_pct` STAT % · `sm_flow_as_of` QTY · `sm_flow_cause` · both `sm_ud_ratio50` STAT · `sm_ud_cause` | KR: foreign + institution net KRW over the last 5 / 20 sessions ÷ the 20-session mean traded value × 100, and the consecutive sessions of a positive net; both: up-day volume ÷ down-day volume over the last [`UD_BARS`] bars | `investor_flows.v1` + D1 | 13F (`SOURCE_NOT_ACTIVE`) + D1 |
//! | `quality` | `q_cash_quality` QTY 1/0 · `q_earn_yield` STAT · `q_ey_pctile` STAT 0–1 · `q_as_of` QTY · `q_cash_cause` · `q_ey_cause` | §3-2a cash quality (operating cash flow > 0 ∧ operating profit > 0, the newest annual statement); earnings yield = annual EPS ÷ the session close (the market's currency), its percentile among the market's names with one (1 = the highest) | `fundamental_periods` + D1 | same |
//! | `insider_treasury` | `it_treasury_60d` QTY 1/0 · `it_as_of` QTY · `it_treasury_cause` · `it_insider_net` STAT shares · `it_insider_cause` | a direct treasury-share acquisition decision (DS005 `tsstkAqDecsn`, not a trust contract, not for employee compensation) received in the last [`TREASURY_DAYS`] days; the insiders' net shares bought in them ([`insider_net`]: Form 4 open-market purchases `P` less sales `S`) | DS005; insiders `INSIDER_KIND_UNSPLIT` (elestock's reported changes are not buys and sells) | treasury `NO_MARKET_WIDE_SOURCE`; `ownership.v1` Form 4 — the scoped symbols only, the rest `OUT_OF_SCOPE` |
//! | `adverse_clear` | `ac_clear` QTY 1/0 · `ac_worst` QTY · `ac_days` QTY · `ac_as_of` QTY · `ac_cause` | 1 when no filing at or below the warn severity (`WARN_THRESHOLD`, −40) was received in the last [`ADVERSE_DAYS`] days; else 0 with the worst severity and the days since the latest | DART titles + DS005 | `sec_filings.v1` |
//!
//! # Unknown is never zero
//!
//! A count over a filing feed is a known 0 only when the feed covers the window; a feed that starts
//! inside it is `WINDOW_SHORT`, one with nothing committed `SOURCE_NOT_ACTIVE`. A filing seen is a
//! fact whatever the coverage (a partial feed only under-counts), so a positive catalyst or a warn
//! filing is stated from a partial feed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Datelike;
use stock_strategy::disclosure::WARN_THRESHOLD;

use crate::consensus::{ConsensusRow, Kind};
use crate::junk::{AnnualFacts, kand, pick_period};
use crate::news_tone::{Tone, ToneCounts};
use crate::staging::PeriodRow;

/// Feature set.
pub const SET_STORY: &str = "scrin_story";
/// Rule version of the measured inputs (definitions, windows, causes). `.3`: the news item reads
/// the tone only — `ns_count_3d` · `ns_count_60d` · `ns_ratio` retired (their consumer, the story
/// table's news item, reads the tone since `story.2026-10-18.2`). `2026-10-19.1`: the 60-day tone
/// fields retired (`ns_good_60d` · `ns_bad_60d` · `ns_neutral_60d` — no reader since G2 strategy M9),
/// the base window [`NEWS_BASE_DAYS`] inside the whole held days, KR counted from the held items only
/// (no `scrin_news` store). `2026-10-19.2`: a KR item counts only when it is about the company
/// searched ([`crate::news_relevance`] — the retired Python's filter; news tone rule `2026-10-19.1`).
/// `2026-10-19.3`: KR writes no `ns_*` row — the runner counts the held items at the decision
/// ([`kr_news_tone`], lead 2026-10-19 (b)); cause 35 `NEWS_ITEMS_PAST_TERMS_WINDOW`.
/// `2026-10-29.1`: the US `catalyst_filing` counts no 8-K 1.01 (+20 before) — the item is a
/// record category (`stock_strategy::disclosure::MATERIAL_AGREEMENT`; lead 2026-10-29, measured:
/// a US name with a 1.01 in the last five sessions trailed the setup pool by 1.2–1.7 % over five
/// sessions), so a covered US name's catalyst is a known 0.
pub const STORY_RULE: &str = "story-inputs.2026-10-29.1";
/// [`STORY_RULE`] as the `rule` row's number.
pub const STORY_RULE_CODE: i64 = 2_026_102_901;
/// `feature_version` of every row of the set.
pub const FEATURE_VERSION: &str = "1.0.0";

/// The `<component>_cause` field naming why a `scrin_story` value field is `MISSING` (the module
/// doc: one cause row per component); `None` for the anchor rows and the cause rows.
pub fn cause_field(field: &str) -> Option<&'static str> {
    if field.ends_with("_cause") || matches!(field, "session" | "rule") {
        return None;
    }
    Some(match field {
        "sm_ud_ratio50" => "sm_ud_cause",
        "q_cash_quality" => "q_cash_cause",
        "it_treasury_60d" | "it_as_of" => "it_treasury_cause",
        "it_insider_net" => "it_insider_cause",
        _ if field.starts_with("eg_") => "eg_cause",
        _ if field.starts_with("es_") => "es_cause",
        _ if field.starts_with("cf_") => "cf_cause",
        _ if field.starts_with("ns_") => "ns_cause",
        _ if field.starts_with("tl_") => "tl_cause",
        _ if field.starts_with("sm_") => "sm_flow_cause",
        _ if field.starts_with("q_") => "q_ey_cause",
        _ if field.starts_with("ac_") => "ac_cause",
        _ => return None,
    })
}

/// A story run field as its readers read it (the runner's card, the stock grade's fill): `row` the
/// field's row (`None` = the run has none, `Some(None)` = `MISSING`), `cause` its component's
/// cause row ([`cause_field`]) — the value, or why there is none: the cause's name whether the
/// field's row is `MISSING` or absent (a component that states no count writes only its cause —
/// `cf_count` where the filing feed does not cover the name), `CAUSE_UNREADABLE` for a code
/// [`STORY_CAUSES`] does not know, `CAUSE_NOT_IN_RUN` for a `MISSING` row without a cause row,
/// `ROW_ABSENT` for neither.
pub fn run_value(row: Option<Option<f64>>, cause: Option<f64>) -> std::result::Result<f64, String> {
    match (row, cause) {
        (Some(Some(value)), _) => Ok(value),
        (_, Some(code)) if code.fract() == 0.0 => Err(Cause::from_code(code as i64)
            .map_or_else(|| "CAUSE_UNREADABLE".to_owned(), |c| c.name().to_owned())),
        (_, Some(_)) => Err("CAUSE_UNREADABLE".to_owned()),
        (Some(None), None) => Err("CAUSE_NOT_IN_RUN".to_owned()),
        (None, None) => Err("ROW_ABSENT".to_owned()),
    }
}

/// Every field of the set (`scrin_story__<field>`), the reader's list.
pub const STORY_FIELDS: [&str; 53] = [
    "session",
    "rule",
    "eg_oi_yoy_pct",
    "eg_rev_yoy_pct",
    "eg_turnaround",
    "eg_period",
    "eg_as_of",
    "eg_cause",
    "es_surprise_pct",
    "es_period_end",
    "es_as_of",
    "es_cause",
    "cf_severity",
    "cf_age",
    "cf_count",
    "cf_as_of",
    "cf_cause",
    "ns_as_of",
    "ns_good_3d",
    "ns_bad_3d",
    "ns_neutral_3d",
    "ns_tone_rule",
    "ns_cause",
    "tl_themes",
    "tl_top_pct",
    "tl_theme_ret20_pct",
    "tl_weight_bp",
    "tl_as_of",
    "tl_cause",
    "sm_net5_adv_pct",
    "sm_net20_adv_pct",
    "sm_streak",
    "sm_13f_change_pct",
    "sm_flow_as_of",
    "sm_flow_cause",
    "sm_ud_ratio50",
    "sm_ud_cause",
    "q_cash_quality",
    "q_earn_yield",
    "q_ey_pctile",
    "q_as_of",
    "q_cash_cause",
    "q_ey_cause",
    "it_treasury_60d",
    "it_as_of",
    "it_treasury_cause",
    "it_insider_net",
    "it_insider_cause",
    "ac_clear",
    "ac_worst",
    "ac_days",
    "ac_as_of",
    "ac_cause",
];

/// `earn_surprise`: a quarter ended more than this many days before the session is stale [U].
pub const SURPRISE_STALE_DAYS: i32 = 200;
/// KR `earn_surprise`: an annual result received more than this many days before the session is
/// stale (a year and the filing lag — the estimates are of fiscal years) [U].
pub const KR_SURPRISE_STALE_DAYS: i32 = 400;
/// `catalyst_filing`: the sessions back (the session included).
pub const CATALYST_SESSIONS: usize = 5;
/// `news_tone`: the recent days (the session's day included).
pub const NEWS_RECENT_DAYS: i32 = 3;
/// `news_tone`: the base days before the recent ones (`news_activity`'s `base_*`): the windows must
/// sit inside the [`crate::screen_sources::NAVER_ITEM_DAYS`] whole days a KR run holds — the oldest
/// day `newest − recent − base` at or after `as_of − (NAVER_ITEM_DAYS − 1)` with the newest read at
/// least `as_of − 1` (older is `READ_STALE`) — so 20 − 2 − 3 = 15 (G2-T4 2026-10-19: the 60 days
/// needed a store of counts past the Naver terms' 21 days).
pub const NEWS_BASE_DAYS: i32 = crate::screen_sources::NAVER_ITEM_DAYS - 2 - NEWS_RECENT_DAYS;
/// `news_tone`: a KR read lists the newest 100 items — a day at most this far after the read before
/// it is taken as covered by it [U].
pub const NEWS_MAX_GAP_DAYS: i32 = 3;
/// `theme_lead`: sessions of the basket return.
pub const THEME_RETURN_SESSIONS: usize = 20;
/// `theme_lead`: the share of a basket's weight whose return must be known.
pub const THEME_MIN_KNOWN_WEIGHT: f64 = 0.5;
/// `smart_money_flow`: the short and long flow windows, sessions.
pub const FLOW_SHORT: usize = 5;
/// See [`FLOW_SHORT`].
pub const FLOW_LONG: usize = 20;
/// `smart_money_flow`: bars of the up/down volume ratio (O'Neil's U/D, 50 days).
pub const UD_BARS: usize = 50;
/// `insider_treasury`: days back.
pub const TREASURY_DAYS: i32 = 60;
/// `adverse_clear`: days back (A11's window).
pub const ADVERSE_DAYS: i32 = 90;

/// The cause codes of the `<component>_cause` rows: `(code, name)`.
pub const STORY_CAUSES: [(i64, &str); 35] = [
    (1, "NO_STATEMENT"),
    (2, "PERIOD_BASE_MISSING"),
    (3, "INPUT_MISSING"),
    (4, "CURRENCY_CHANGE"),
    (5, "BASE_NOT_POSITIVE"),
    (6, "NO_CONSENSUS_SOURCE"),
    (7, "NO_SURPRISE_ROW"),
    (8, "SURPRISE_STALE"),
    (9, "ESTIMATE_ZERO"),
    (10, "SOURCE_NOT_ACTIVE"),
    (11, "WINDOW_SHORT"),
    (12, "NOT_IN_COVERAGE"),
    (13, "READ_STALE"),
    (14, "READ_GAP"),
    (15, "NEWS_COUNT_HISTORY_SHORT"),
    (16, "BASE_ZERO"),
    (17, "NOT_IN_THEME"),
    (18, "BASKET_RETURN_UNKNOWN"),
    (19, "FLOW_NOT_INGESTED"),
    (20, "FLOW_SESSION_NOT_COVERED"),
    (21, "ADV_UNKNOWN"),
    (22, "D1_HISTORY_SHORT"),
    (23, "SERIES_CUT"),
    (24, "NO_BAR"),
    (25, "NO_DOWN_VOLUME"),
    (26, "NO_MARKET_WIDE_SOURCE"),
    (27, "SESSIONS_SHORT"),
    (28, "ESTIMATE_HISTORY_SHORT"),
    (29, "OUT_OF_SCOPE"),
    (30, "SEC_FILER_NOT_READ"),
    (31, "SEC_LIST_WINDOW_SHORT"),
    (32, "SEC_FILER_READ_STALE"),
    (33, "INSIDER_KIND_UNSPLIT"),
    (34, "NEWS_TONE_HISTORY_SHORT"),
    (35, "NEWS_ITEMS_PAST_TERMS_WINDOW"),
];

/// Why a value is missing ([`STORY_CAUSES`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cause {
    /// No statement known.
    NoStatement,
    /// The same period a year before is not known.
    PeriodBaseMissing,
    /// A value the input needs is missing.
    InputMissing,
    /// The two periods are in different currencies (or the statement's is not the price's).
    CurrencyChange,
    /// The base is not positive: a YoY is not defined (the turnaround flag decides).
    BaseNotPositive,
    /// No consensus source exists for the market.
    NoConsensusSource,
    /// The consensus source has no reported quarter of this name.
    NoSurpriseRow,
    /// The newest reported quarter is older than [`SURPRISE_STALE_DAYS`].
    SurpriseStale,
    /// The estimate is 0.
    EstimateZero,
    /// The source has nothing committed.
    SourceNotActive,
    /// The feed starts inside the window.
    WindowShort,
    /// A scoped source never read this name.
    NotInCoverage,
    /// The newest complete read is older than the day before the session.
    ReadStale,
    /// The reads leave a hole in the window.
    ReadGap,
    /// The counted days start inside the window (the reads began inside it).
    NewsCountHistoryShort,
    /// The base count is 0 — the count ratio's cause; no input states it since `ns_ratio` was
    /// retired (`story-inputs.2026-10-18.3`), the code stays.
    BaseZero,
    /// No theme basket holds it (a known 0, not an unknown).
    NotInTheme,
    /// Its themes' basket returns are not known.
    BasketReturnUnknown,
    /// A session's flow is not ingested for it.
    FlowNotIngested,
    /// A session of the window is not covered by the flows.
    FlowSessionNotCovered,
    /// The mean traded value is not known.
    AdvUnknown,
    /// Fewer bars than the window.
    D1HistoryShort,
    /// A price cut inside the window.
    SeriesCut,
    /// No bar at the session.
    NoBar,
    /// The window has no down-day volume (the ratio is not defined).
    NoDownVolume,
    /// No market-wide source exists.
    NoMarketWideSource,
    /// Fewer market sessions than the window.
    SessionsShort,
    /// No estimate made before the result is held: the estimate history starts after it.
    EstimateHistoryShort,
    /// The scoped source (Form 4) does not read this name.
    OutOfScope,
    /// No `sec_filers` read of the filer by the cutoff.
    SecFilerNotRead,
    /// The filer's list was not read back to the window's start.
    SecListWindowShort,
    /// The filer's latest read is more than 8 days before the cutoff.
    SecFilerReadStale,
    /// The source's reported holding changes are not split into buys and sells (KR elestock: an
    /// appointment or a grant is a change too).
    InsiderKindUnsplit,
    /// A counted day without its tone — no producer states one now (every day is counted from the
    /// held items with its tone; the `scrin_news` days stored before their tone are retired); the
    /// code stays.
    NewsToneHistoryShort,
    /// The windows reach before the days the KR store held whole when it was read — a replay more
    /// than about 16 days back: the Naver items of those days were deleted (terms K1, 21 days) and
    /// no count of them is kept.
    NewsItemsPastTermsWindow,
}

impl Cause {
    /// Every cause, in [`STORY_CAUSES`] order.
    pub const ALL: [Cause; 35] = [
        Cause::NoStatement,
        Cause::PeriodBaseMissing,
        Cause::InputMissing,
        Cause::CurrencyChange,
        Cause::BaseNotPositive,
        Cause::NoConsensusSource,
        Cause::NoSurpriseRow,
        Cause::SurpriseStale,
        Cause::EstimateZero,
        Cause::SourceNotActive,
        Cause::WindowShort,
        Cause::NotInCoverage,
        Cause::ReadStale,
        Cause::ReadGap,
        Cause::NewsCountHistoryShort,
        Cause::BaseZero,
        Cause::NotInTheme,
        Cause::BasketReturnUnknown,
        Cause::FlowNotIngested,
        Cause::FlowSessionNotCovered,
        Cause::AdvUnknown,
        Cause::D1HistoryShort,
        Cause::SeriesCut,
        Cause::NoBar,
        Cause::NoDownVolume,
        Cause::NoMarketWideSource,
        Cause::SessionsShort,
        Cause::EstimateHistoryShort,
        Cause::OutOfScope,
        Cause::SecFilerNotRead,
        Cause::SecListWindowShort,
        Cause::SecFilerReadStale,
        Cause::InsiderKindUnsplit,
        Cause::NewsToneHistoryShort,
        Cause::NewsItemsPastTermsWindow,
    ];

    /// Its `<component>_cause` code.
    pub fn code(self) -> i64 {
        let at = Cause::ALL.iter().position(|c| *c == self).unwrap_or(0);
        STORY_CAUSES[at].0
    }

    /// Its name.
    pub fn name(self) -> &'static str {
        let at = Cause::ALL.iter().position(|c| *c == self).unwrap_or(0);
        STORY_CAUSES[at].1
    }

    /// The cause of a code.
    pub fn from_code(code: i64) -> Option<Cause> {
        STORY_CAUSES
            .iter()
            .position(|(c, _)| *c == code)
            .map(|at| Cause::ALL[at])
    }
}

/// A measured value, or why it is missing.
pub type Reading<T> = Result<T, Cause>;

/// The first missing cause of a component's readings.
pub fn first_cause(causes: &[Option<Cause>]) -> Option<Cause> {
    causes.iter().copied().flatten().next()
}

// ── earn_growth ─────────────────────────────────────────────────────────────

/// `earn_growth`'s readings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EarnGrowth {
    /// `(fiscal year, quarter)` of the newest period (4 = annual).
    pub period: Option<(i32, i32)>,
    /// Its receipt day (`Date32`).
    pub as_of: Option<i32>,
    /// Operating profit YoY, percent.
    pub oi_yoy_pct: Reading<f64>,
    /// Revenue YoY, percent.
    pub rev_yoy_pct: Reading<f64>,
    /// Loss to profit (base ≤ 0, now > 0).
    pub turnaround: Reading<bool>,
}

/// A three-month quarter (1–3) or an annual statement: the periods whose flows compare a year apart.
fn flow_period(r: &PeriodRow) -> bool {
    match r.period_type.as_str() {
        "ANNUAL" => true,
        "QUARTERLY" => {
            r.income_basis.as_deref() == Some("QUARTER_3M")
                && r.fiscal_quarter.is_some_and(|q| (1..=3).contains(&q))
        }
        _ => false,
    }
}

/// `(now / base − 1) × 100` over a positive base.
fn yoy(now: Option<f64>, base: Option<f64>) -> Reading<f64> {
    match (now, base) {
        (Some(now), Some(base)) if base > 0.0 => Ok((now / base - 1.0) * 100.0),
        (Some(_), Some(_)) => Err(Cause::BaseNotPositive),
        _ => Err(Cause::InputMissing),
    }
}

/// `earn_growth` of one name at `as_of` / `cutoff_ns` (module doc).
pub fn earn_growth(rows: &[&PeriodRow], as_of: i32, cutoff_ns: i64) -> EarnGrowth {
    let Some(now) = pick_period(rows, as_of, cutoff_ns, &flow_period, None) else {
        return EarnGrowth {
            period: None,
            as_of: None,
            oi_yoy_pct: Err(Cause::NoStatement),
            rev_yoy_pct: Err(Cause::NoStatement),
            turnaround: Err(Cause::NoStatement),
        };
    };
    let period = Some((now.fiscal_year, now.quarter));
    let base = pick_period(
        rows,
        as_of,
        cutoff_ns,
        &flow_period,
        Some((now.fiscal_year - 1, now.quarter)),
    );
    let missing = |cause: Cause| EarnGrowth {
        period,
        as_of: Some(now.available_date),
        oi_yoy_pct: Err(cause),
        rev_yoy_pct: Err(cause),
        turnaround: Err(cause),
    };
    let Some(base) = base else {
        return missing(Cause::PeriodBaseMissing);
    };
    if base.currency() != now.currency() {
        return missing(Cause::CurrencyChange);
    }
    let (op_now, op_base) = (
        now.field("operating_profit"),
        base.field("operating_profit"),
    );
    EarnGrowth {
        period,
        as_of: Some(now.available_date),
        oi_yoy_pct: yoy(op_now, op_base),
        rev_yoy_pct: yoy(now.field("revenue"), base.field("revenue")),
        turnaround: match (op_now, op_base) {
            (Some(now), Some(base)) => Ok(base <= 0.0 && now > 0.0),
            _ => Err(Cause::InputMissing),
        },
    }
}

// ── earn_surprise ───────────────────────────────────────────────────────────

/// `earn_surprise`'s readings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surprise {
    /// `(actual − estimate) / |estimate| × 100`.
    pub surprise_pct: Reading<f64>,
    /// The quarter's end (`Date32`).
    pub period_end: Option<i32>,
    /// The day the read was received (`Date32`, UTC).
    pub as_of: Option<i32>,
}

/// `earn_surprise` of one name from its `consensus.v1` rows (module doc): of each quarter's EPS
/// `ACTUAL` and `ESTIMATE`, the value received last by `cutoff_ns` and observed by `as_of`.
pub fn earn_surprise(rows: &[&ConsensusRow], as_of: i32, cutoff_ns: i64) -> Surprise {
    // period end → stat → (received, value)
    let mut held: BTreeMap<i32, BTreeMap<&str, (i64, f64)>> = BTreeMap::new();
    for row in rows {
        if row.kind != Kind::Surprise
            || row.metric != "eps"
            || row.available_at_ns > cutoff_ns
            || row.observed_on > as_of
        {
            continue;
        }
        let (Some(end), Some(value)) = (row.period_end, row.value.filter(|v| v.is_finite())) else {
            continue;
        };
        if !matches!(row.stat.as_str(), "ACTUAL" | "ESTIMATE") {
            continue;
        }
        let slot = held.entry(end).or_default();
        if slot
            .get(row.stat.as_str())
            .is_none_or(|(at, _)| row.available_at_ns >= *at)
        {
            slot.insert(row.stat.as_str(), (row.available_at_ns, value));
        }
    }
    let newest = held
        .iter()
        .rev()
        .find_map(|(end, stats)| Some((*end, stats.get("ACTUAL")?, stats.get("ESTIMATE")?)));
    let Some((end, actual, estimate)) = newest else {
        return Surprise {
            surprise_pct: Err(Cause::NoSurpriseRow),
            period_end: None,
            as_of: None,
        };
    };
    let received = actual.0.max(estimate.0);
    let day = received.div_euclid(86_400_000_000_000);
    let as_of_day = i32::try_from(day).ok();
    let surprise_pct = if end < as_of - SURPRISE_STALE_DAYS {
        Err(Cause::SurpriseStale)
    } else if estimate.1 == 0.0 {
        Err(Cause::EstimateZero)
    } else {
        Ok((actual.1 - estimate.1) / estimate.1.abs() * 100.0)
    };
    Surprise {
        surprise_pct,
        period_end: Some(end),
        as_of: as_of_day,
    }
}

/// KR `earn_surprise`: the newest annual statement's EPS against the KIS house estimate of that
/// fiscal year made before its receipt (`consensus.v1` `ESTIMATE` `eps` rows of the name, source
/// `kis_estimate_perform` — one house, the only KR estimate source: `observed_on` before the
/// receipt day, received by the cutoff; the latest such estimate). `estimates_since` = the first
/// receipt (UTC ns) of any KR estimate: an estimate history that starts after the receipt is
/// `ESTIMATE_HISTORY_SHORT` (the `kr_est` snapshots start 2026-10).
pub fn kr_surprise(
    estimates: &[&ConsensusRow],
    latest: Option<&AnnualFacts>,
    estimates_since: Option<i64>,
    as_of: i32,
    cutoff_ns: i64,
) -> Surprise {
    let missing = |cause: Cause, end: Option<i32>, at: Option<i32>| Surprise {
        surprise_pct: Err(cause),
        period_end: end,
        as_of: at,
    };
    let Some(since) = estimates_since else {
        return missing(Cause::SourceNotActive, None, None);
    };
    let Some(latest) = latest else {
        return missing(Cause::NoStatement, None, None);
    };
    let received = latest.available_date;
    let year_of = |day: i32| crate::time::date_of(day).map(|d| d.year());
    let estimate = estimates
        .iter()
        .filter(|r| {
            r.kind == Kind::Estimate
                && r.metric == "eps"
                && r.available_at_ns <= cutoff_ns
                && r.observed_on < received
                && r.period_end.and_then(year_of) == Some(latest.fiscal_year)
        })
        .filter_map(|r| {
            r.value
                .filter(|v| v.is_finite())
                .map(|v| (r.observed_on, r.available_at_ns, v, r.period_end))
        })
        .max_by_key(|(observed, at, _, _)| (*observed, *at));
    let Some((_, _, value, end)) = estimate else {
        let first_day = i32::try_from(since.div_euclid(86_400_000_000_000)).unwrap_or(i32::MAX);
        let cause = if first_day >= received {
            Cause::EstimateHistoryShort
        } else {
            Cause::NoSurpriseRow
        };
        return missing(cause, None, Some(received));
    };
    let surprise_pct = match latest.eps.filter(|v| v.is_finite()) {
        None => Err(Cause::InputMissing),
        Some(_) if received < as_of - KR_SURPRISE_STALE_DAYS => Err(Cause::SurpriseStale),
        Some(_) if value == 0.0 => Err(Cause::EstimateZero),
        Some(eps) => Ok((eps - value) / value.abs() * 100.0),
    };
    Surprise {
        surprise_pct,
        period_end: end,
        as_of: Some(received),
    }
}

/// `insider_treasury`'s insider leg (US Form 4): the net shares the insiders bought (open-market
/// purchases `P` less sales `S`, `trades` = `(transaction day, signed shares)`) in the last
/// [`TREASURY_DAYS`] days; `None` = the scoped source holds no filing of the name (`OUT_OF_SCOPE`).
pub fn insider_net(trades: Option<&[(i32, f64)]>, as_of: i32) -> Reading<f64> {
    let trades = trades.ok_or(Cause::OutOfScope)?;
    let from = as_of - TREASURY_DAYS;
    Ok(trades
        .iter()
        .filter(|(day, shares)| (from..=as_of).contains(day) && shares.is_finite())
        .map(|(_, shares)| shares)
        .sum())
}

/// The story cause of an `sec_filings` window that cannot be counted
/// ([`crate::sec_filings::WindowRead::cause`]).
pub fn sec_window_cause(cause: &str) -> Cause {
    match cause {
        crate::sec_filings::CAUSE_NOT_READ => Cause::SecFilerNotRead,
        crate::sec_filings::CAUSE_WINDOW_SHORT => Cause::SecListWindowShort,
        crate::sec_filings::CAUSE_READ_STALE => Cause::SecFilerReadStale,
        _ => Cause::SourceNotActive,
    }
}

// ── filing feeds: catalyst · treasury · adverse ─────────────────────────────

/// One filing as the story reads it: its receipt day and its category severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classified {
    /// Receipt day (`Date32`).
    pub day: i32,
    /// `stock_strategy::disclosure::classify` severity.
    pub severity: i16,
}

/// How far back a feed is complete: `Ok(day)` = from that day through the session.
pub type FeedCoverage = Result<i32, Cause>;

/// The US filings the story reads of `(day, form and items)` (`sec_filings.v1`, the kernel's
/// spelling `8-K:3.02,9.01`): the adverse ones only — the primary classification, or a counted
/// offering's. No US filing is a positive (an 8-K 1.01 is recorded, not the catalyst —
/// `stock_strategy::disclosure::MATERIAL_AGREEMENT`, rule `2026-10-29.1`), so `catalyst_filing`
/// over a covering feed is a known 0.
pub fn us_classified<'a>(filings: impl IntoIterator<Item = (i32, &'a str)>) -> Vec<Classified> {
    use stock_strategy::disclosure::{classify, classify_offering};
    filings
        .into_iter()
        .filter_map(|(day, text)| {
            let severity =
                classify_offering(text).map_or_else(|| classify(text).severity, |c| c.severity);
            (severity < 0).then_some(Classified { day, severity })
        })
        .collect()
}

/// Whether a feed decides "none" over a window starting `from`.
fn none_decided(coverage: FeedCoverage, from: i32) -> Reading<()> {
    match coverage {
        Ok(since) if since <= from => Ok(()),
        Ok(_) => Err(Cause::WindowShort),
        Err(cause) => Err(cause),
    }
}

/// `catalyst_filing`'s readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Catalyst {
    /// The strongest positive filing's severity; 0 = none in a covered window.
    pub severity: Reading<i64>,
    /// Its age in sessions (0 = the session).
    pub age: Option<i64>,
    /// Positive filings in the window.
    pub count: Option<i64>,
    /// Its receipt day.
    pub as_of: Option<i32>,
}

/// `catalyst_filing` over `filings` and the last [`CATALYST_SESSIONS`] market sessions
/// (`sessions`, ascending, the judged one last).
pub fn catalyst(filings: &[Classified], coverage: FeedCoverage, sessions: &[i32]) -> Catalyst {
    let empty = |cause: Cause| Catalyst {
        severity: Err(cause),
        age: None,
        count: None,
        as_of: None,
    };
    if sessions.len() < CATALYST_SESSIONS {
        return empty(Cause::SessionsShort);
    }
    let window = &sessions[sessions.len() - CATALYST_SESSIONS..];
    let (from, to) = (window[0], window[CATALYST_SESSIONS - 1]);
    let n = CATALYST_SESSIONS as i64;
    // Age: the sessions of the window on or after the filing's day, less one.
    let age_of = |day: i32| window.iter().filter(|s| **s >= day).count() as i64 - 1;
    let positive: Vec<(i64, i64, i32)> = filings
        .iter()
        .filter(|f| f.severity > 0 && (from..=to).contains(&f.day))
        .map(|f| (i64::from(f.severity), age_of(f.day), f.day))
        .collect();
    let best = positive
        .iter()
        .copied()
        .max_by_key(|(severity, age, day)| (severity * (n - age), *day));
    match best {
        Some((severity, age, day)) => Catalyst {
            severity: Ok(severity),
            age: Some(age),
            count: Some(positive.len() as i64),
            as_of: Some(day),
        },
        None => match none_decided(coverage, from) {
            Ok(()) => Catalyst {
                severity: Ok(0),
                age: None,
                count: Some(0),
                as_of: Some(to),
            },
            Err(cause) => empty(cause),
        },
    }
}

/// `insider_treasury`'s treasury leg: a direct acquisition decision received in the last
/// [`TREASURY_DAYS`] days (`days` = its receipt days); `(reading, its day)`.
pub fn treasury_buy(
    days: &[i32],
    coverage: FeedCoverage,
    as_of: i32,
) -> (Reading<bool>, Option<i32>) {
    let from = as_of - TREASURY_DAYS;
    let latest = days
        .iter()
        .copied()
        .filter(|d| (from..=as_of).contains(d))
        .max();
    match latest {
        Some(day) => (Ok(true), Some(day)),
        None => (none_decided(coverage, from).map(|()| false), Some(as_of)),
    }
}

/// `adverse_clear`'s readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdverseClear {
    /// 1 = no warn-or-worse filing in the window.
    pub clear: Reading<bool>,
    /// The worst severity seen (when not clear).
    pub worst: Option<i64>,
    /// Calendar days since the latest warn-or-worse filing (when not clear).
    pub days: Option<i64>,
    /// The latest such filing's day, or the session when clear.
    pub as_of: Option<i32>,
}

/// `adverse_clear` over `filings` at `as_of`.
pub fn adverse_clear(filings: &[Classified], coverage: FeedCoverage, as_of: i32) -> AdverseClear {
    let from = as_of - ADVERSE_DAYS;
    let warns: Vec<&Classified> = filings
        .iter()
        .filter(|f| f.severity <= WARN_THRESHOLD && (from..=as_of).contains(&f.day))
        .collect();
    let worst = warns.iter().map(|f| i64::from(f.severity)).min();
    let latest = warns.iter().map(|f| f.day).max();
    match latest {
        Some(day) => AdverseClear {
            clear: Ok(false),
            worst,
            days: Some(i64::from(as_of - day)),
            as_of: Some(day),
        },
        None => AdverseClear {
            clear: none_decided(coverage, from).map(|()| true),
            worst: None,
            days: None,
            as_of: Some(as_of),
        },
    }
}

// ── news_tone ───────────────────────────────────────────────────────────────

/// The first day of the news window at `as_of`: the base days before the recent ones before the
/// newest read (which is at most a day before `as_of`).
pub fn news_window_start(as_of: i32) -> i32 {
    as_of - 1 - NEWS_RECENT_DAYS - NEWS_BASE_DAYS
}

/// The completed days one name's reads list (module doc): `reads` = `(read day, the earliest
/// publication day it asked — None for a newest-first search)`, the complete reads received by the
/// cutoff. A read lists the days from its window's first day (a newest-first search: the
/// [`NEWS_MAX_GAP_DAYS`] days before it) through the day before it — its own day is not over —,
/// kept from [`news_window_start`] on.
pub fn covered_days(reads: &[(i32, Option<i32>)], as_of: i32) -> BTreeSet<i32> {
    let floor = news_window_start(as_of);
    let mut out = BTreeSet::new();
    for (read, from) in reads.iter().filter(|(day, _)| *day <= as_of) {
        let first = from.unwrap_or(read - NEWS_MAX_GAP_DAYS).max(floor);
        for day in first..*read {
            out.insert(day);
        }
    }
    out
}

/// Items per covered day: each day of `covered` with the items of `published` (local publication
/// days, each item once) on it — 0 on a covered day without one.
pub fn day_counts(published: &[i32], covered: &BTreeSet<i32>) -> BTreeMap<i32, i64> {
    let mut out: BTreeMap<i32, i64> = covered.iter().map(|d| (*d, 0)).collect();
    for day in published {
        if let Some(n) = out.get_mut(day) {
            *n += 1;
        }
    }
    out
}

/// Headlines per covered day by tone: each day of `covered` with the tones of `published` (local
/// publication day, the headline's [`crate::news_tone`] tone; each item once) on it — all zero on a
/// covered day without one.
pub fn day_tones(published: &[(i32, Tone)], covered: &BTreeSet<i32>) -> BTreeMap<i32, ToneCounts> {
    let mut out: BTreeMap<i32, ToneCounts> = covered
        .iter()
        .map(|d| (*d, ToneCounts::default()))
        .collect();
    for (day, tone) in published {
        if let Some(counts) = out.get_mut(day) {
            counts.add(*tone);
        }
    }
    out
}

/// The news tone's readings: the headlines of the two news windows ([`news_windows`]) by tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewsTone {
    /// The [`NEWS_RECENT_DAYS`] completed days before the newest read.
    pub recent: Reading<ToneCounts>,
    /// The [`NEWS_BASE_DAYS`] days before them.
    pub base: Reading<ToneCounts>,
    /// The newest complete read day.
    pub as_of: Option<i32>,
}

/// The two news windows at the newest complete read day `newest`, each summed on its
/// own (`days` = counted day → its value, `None` = counted without it): a window needs every day
/// counted (`READ_GAP`; `NEWS_COUNT_HISTORY_SHORT` when the days start inside it) and known
/// (`unknown`); a stale or missing newest read decides both. Returns `(recent, base, newest)`.
pub fn news_windows<T: Copy>(
    days: &BTreeMap<i32, Option<T>>,
    newest: Option<i32>,
    as_of: i32,
    unknown: Cause,
    zero: T,
    add: impl Fn(T, T) -> T,
) -> (Reading<T>, Reading<T>, Option<i32>) {
    let Some(newest) = newest.filter(|d| *d <= as_of) else {
        return (Err(Cause::NotInCoverage), Err(Cause::NotInCoverage), None);
    };
    if newest < as_of - 1 {
        return (Err(Cause::ReadStale), Err(Cause::ReadStale), Some(newest));
    }
    let recent_from = newest - NEWS_RECENT_DAYS;
    let base_from = recent_from - NEWS_BASE_DAYS;
    let window = |lo: i32, hi: i32| -> Reading<T> {
        if days.keys().next().is_none_or(|first| *first > lo) {
            return Err(Cause::NewsCountHistoryShort);
        }
        let mut sum = zero;
        for day in lo..hi {
            match days.get(&day) {
                None => return Err(Cause::ReadGap),
                Some(None) => return Err(unknown),
                Some(Some(value)) => sum = add(sum, *value),
            }
        }
        Ok(sum)
    };
    (
        window(recent_from, newest),
        window(base_from, recent_from),
        Some(newest),
    )
}

/// The news tone of one name from `days` (counted day → its headlines by tone, `None` = counted
/// without its tone — a KR day counted before the tone was stored) and its newest complete read day
/// `newest` ([`news_windows`]: each window on its own, a day without its tone
/// `NEWS_TONE_HISTORY_SHORT`), so the recent days' tone stands while the base is still short.
pub fn news_tone(
    days: &BTreeMap<i32, Option<ToneCounts>>,
    newest: Option<i32>,
    as_of: i32,
) -> NewsTone {
    let (recent, base, as_of) = news_windows(
        days,
        newest,
        as_of,
        Cause::NewsToneHistoryShort,
        ToneCounts::default(),
        ToneCounts::plus,
    );
    NewsTone {
        recent,
        base,
        as_of,
    }
}

/// One held `company_news.v1` KR row as the readers count it ([`held_news`]): its receipt, its
/// publication (an item) and what it adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldNews {
    /// The receipt that listed it (`available_at_ns`).
    pub available_ns: i64,
    /// An item's publication instant.
    pub published_ns: Option<i64>,
    /// The read or the item ([`crate::screen_sources::news_entry`]: a complete read, an item about
    /// the company searched with its tone).
    pub entry: crate::screen_sources::NewsEntry,
}

/// The KR `company_news.v1` `rows` as [`kr_news_tone`] counts them, by ticker: each complete read and
/// each item about the company searched (the relevance rule with the listed `names`), its tone read
/// once — the screen's admission rule ([`crate::screen_sources::news_entry`]) with no cutoff yet.
pub fn held_news(
    rows: &[crate::company_news::NewsRow],
    names: &crate::news_relevance::ListedNames,
) -> HashMap<String, Vec<HeldNews>> {
    let mut relevance = crate::news_relevance::Relevance::new(names);
    let mut out: HashMap<String, Vec<HeldNews>> = HashMap::new();
    for row in rows.iter().filter(|r| r.market == crate::company_news::KR) {
        let Some(entry) = crate::screen_sources::news_entry(
            row,
            chrono_tz::Asia::Seoul,
            crate::news_tone::Lang::Ko,
            i64::MAX,
            Some(&mut relevance),
        ) else {
            continue;
        };
        out.entry(row.ticker.clone()).or_default().push(HeldNews {
            available_ns: row.available_at_ns,
            published_ns: row.published_at_ns,
            entry,
        });
    }
    out
}

/// The KR news tone of one name at the decision instant `at_ns` (the story's news item; lead
/// 2026-10-19 (b): no count of a Naver item is stored, so the runner counts at the decision) from
/// its held rows `held` as the store held them at `read_ns`: the rows received by `at_ns`, the items
/// published by it, the story's windows ([`news_tone`], the screen's and `news_activity`'s rule)
/// over the days held whole — from [`crate::screen_inputs::kr_floor`] of the read's Seoul day and of
/// the decision's. A recent window reaching before the days held whole at the read is
/// [`Cause::NewsItemsPastTermsWindow`] (a replay of a decision more than about 16 days before the
/// read), never a count of what is left.
pub fn kr_news_tone(held: &[HeldNews], at_ns: i64, read_ns: i64) -> NewsTone {
    use crate::screen_inputs::{kr_floor, news_days};
    let day_of =
        |ns: i64| crate::time::session_date(chrono_tz::Asia::Seoul, ns).map(crate::time::date32);
    let Some(as_of) = day_of(at_ns) else {
        return NewsTone {
            recent: Err(Cause::NotInCoverage),
            base: Err(Cause::NotInCoverage),
            as_of: None,
        };
    };
    let held_from = day_of(read_ns).map(kr_floor);
    let mut own = crate::screen_sources::TickerNews::default();
    for h in held
        .iter()
        .filter(|h| h.available_ns <= at_ns && h.published_ns.is_none_or(|p| p <= at_ns))
    {
        own.push(h.entry);
    }
    let newest = own
        .reads
        .iter()
        .map(|(day, _)| *day)
        .filter(|day| *day <= as_of)
        .max();
    if let (Some(newest), Some(from)) = (newest, held_from)
        && newest >= as_of - 1
        && newest - NEWS_RECENT_DAYS < from
    {
        return NewsTone {
            recent: Err(Cause::NewsItemsPastTermsWindow),
            base: Err(Cause::NewsItemsPastTermsWindow),
            as_of: Some(newest),
        };
    }
    let covered = covered_days(&own.reads, as_of);
    let floor = held_from.map_or(kr_floor(as_of), |from| from.max(kr_floor(as_of)));
    let (_, tones) = news_days(&own, &covered, Some(floor));
    news_tone(&tones, newest, as_of)
}

/// The KR story run's news columns at a decision ([`kr_news_tone`]'s `tone` — the KR run writes no
/// `ns_*` row, its readers count the held items at the decision): `ns_as_of` (`NOT_IN_COVERAGE`
/// without a read), `ns_good_3d` · `ns_bad_3d` · `ns_neutral_3d` (the recent window's counts or its
/// cause) and `ns_tone_rule` ([`crate::news_tone::RULE_CODE`]) — the runner's (`stock-host`
/// `runner_inputs::LakeInputs::story_run`) and the grade fill's ([`crate::grade_inputs`]) one
/// reading.
pub fn kr_news_columns(tone: &NewsTone) -> Vec<(String, std::result::Result<f64, String>)> {
    let count = |part: fn(&ToneCounts) -> i64| {
        tone.recent
            .as_ref()
            .map(|c| part(c) as f64)
            .map_err(|cause| cause.name().to_owned())
    };
    vec![
        (
            "ns_as_of".to_owned(),
            tone.as_of
                .and_then(crate::screen_sources::yyyymmdd)
                .map(|d| d as f64)
                .ok_or_else(|| Cause::NotInCoverage.name().to_owned()),
        ),
        ("ns_good_3d".to_owned(), count(|c| c.good)),
        ("ns_bad_3d".to_owned(), count(|c| c.bad)),
        ("ns_neutral_3d".to_owned(), count(|c| c.neutral)),
        (
            "ns_tone_rule".to_owned(),
            Ok(crate::news_tone::RULE_CODE as f64),
        ),
    ]
}

// ── theme_lead ──────────────────────────────────────────────────────────────

/// A basket's return: the members' returns weighted by their weight, when the known members carry
/// at least [`THEME_MIN_KNOWN_WEIGHT`] of the basket's weight (`(weight_bp, return)` per member).
pub fn basket_return(members: &[(i64, Option<f64>)]) -> Option<f64> {
    let total: i64 = members.iter().map(|(w, _)| (*w).max(0)).sum();
    let known: Vec<(f64, f64)> = members
        .iter()
        .filter_map(|(w, r)| r.filter(|r| r.is_finite()).map(|r| ((*w).max(0) as f64, r)))
        .collect();
    let known_weight: f64 = known.iter().map(|(w, _)| w).sum();
    if total <= 0 || known_weight < THEME_MIN_KNOWN_WEIGHT * total as f64 || known_weight <= 0.0 {
        return None;
    }
    Some(known.iter().map(|(w, r)| w * r).sum::<f64>() / known_weight)
}

/// `theme_lead`'s readings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeLead {
    /// Themes holding it whose basket return is known.
    pub themes: i64,
    /// The share of the market's themes (with a known return) above its best theme.
    pub top_pct: Reading<f64>,
    /// That theme's basket return, percent.
    pub ret20_pct: Option<f64>,
    /// Its weight in that theme, basis points.
    pub weight_bp: Option<i64>,
}

/// `theme_lead` of one name: `memberships` = `(theme index, its weight_bp)`, `returns` = every
/// theme's basket return of the market (index = theme).
pub fn theme_lead(memberships: &[(usize, i64)], returns: &[Option<f64>]) -> ThemeLead {
    let known: Vec<f64> = returns.iter().copied().flatten().collect();
    let n = known.len() as f64;
    let mut best: Option<(f64, f64, i64)> = None;
    let mut themes = 0i64;
    for (theme, weight) in memberships {
        let Some(ret) = returns.get(*theme).copied().flatten() else {
            continue;
        };
        themes += 1;
        let above = known.iter().filter(|r| **r > ret).count() as f64;
        let top = above / n;
        let better = best.is_none_or(|(held, _, held_weight)| match top.total_cmp(&held) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Equal => *weight > held_weight,
            std::cmp::Ordering::Greater => false,
        });
        if better {
            best = Some((top, ret, *weight));
        }
    }
    match best {
        Some((top, ret, weight)) => ThemeLead {
            themes,
            top_pct: Ok(top),
            ret20_pct: Some(ret * 100.0),
            weight_bp: Some(weight),
        },
        None => ThemeLead {
            themes: 0,
            top_pct: Err(if memberships.is_empty() {
                Cause::NotInTheme
            } else {
                Cause::BasketReturnUnknown
            }),
            ret20_pct: None,
            weight_bp: None,
        },
    }
}

// ── smart_money_flow ────────────────────────────────────────────────────────

/// `smart_money_flow`'s KR flow readings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmartMoney {
    /// The last [`FLOW_SHORT`] sessions' net ÷ ADV, percent.
    pub net5_adv_pct: Reading<f64>,
    /// The last [`FLOW_LONG`] sessions' net ÷ ADV, percent.
    pub net20_adv_pct: Reading<f64>,
    /// Consecutive sessions of a positive net, ending at the newest.
    pub streak: Reading<i64>,
}

/// KR `smart_money_flow` from `nets` (foreign + institution net KRW per session, oldest first, the
/// last [`FLOW_LONG`] sessions; `Err` = not known for it) and `adv` (the 20-session mean traded
/// value, KRW).
pub fn smart_money(nets: &[Reading<f64>], adv: Option<f64>) -> SmartMoney {
    let sum_last = |k: usize| -> Reading<f64> {
        if nets.len() < k {
            return Err(Cause::FlowSessionNotCovered);
        }
        let mut sum = 0.0;
        for net in &nets[nets.len() - k..] {
            sum += (*net)?;
        }
        let adv = adv
            .filter(|a| a.is_finite() && *a > 0.0)
            .ok_or(Cause::AdvUnknown)?;
        Ok(sum / adv * 100.0)
    };
    let streak = if nets.len() < FLOW_LONG {
        Err(Cause::FlowSessionNotCovered)
    } else {
        let mut run = 0i64;
        let mut out = Ok(0);
        for net in nets.iter().rev() {
            match net {
                Ok(v) if *v > 0.0 => run += 1,
                Ok(_) => {
                    out = Ok(run);
                    break;
                }
                Err(cause) => {
                    out = Err(*cause);
                    break;
                }
            }
            out = Ok(run);
        }
        out
    };
    SmartMoney {
        net5_adv_pct: sum_last(FLOW_SHORT),
        net20_adv_pct: sum_last(FLOW_LONG),
        streak,
    }
}

/// The up/down volume ratio over the last [`UD_BARS`] bars: the volume of the bars that closed up
/// over the bar before ÷ that of the bars that closed down (`close` and `volume` aligned, oldest
/// first, at least `UD_BARS + 1` bars, no cut inside — the caller's check).
pub fn ud_ratio(close: &[f64], volume: &[f64]) -> Reading<f64> {
    if close.len() < UD_BARS + 1 || volume.len() != close.len() {
        return Err(Cause::D1HistoryShort);
    }
    let start = close.len() - UD_BARS;
    let (mut up, mut down) = (0.0, 0.0);
    for (pair, vol) in close[start - 1..].windows(2).zip(&volume[start..]) {
        let (before, now, vol) = (pair[0], pair[1], *vol);
        if !(now.is_finite() && before.is_finite() && vol.is_finite()) {
            return Err(Cause::InputMissing);
        }
        if now > before {
            up += vol;
        } else if now < before {
            down += vol;
        }
    }
    if down > 0.0 {
        Ok(up / down)
    } else {
        Err(Cause::NoDownVolume)
    }
}

// ── quality ─────────────────────────────────────────────────────────────────

/// §3-2a cash quality of the newest annual statement: operating cash flow > 0 ∧ operating profit
/// > 0 (a known non-positive leg decides).
pub fn cash_quality(latest: Option<&AnnualFacts>) -> Reading<bool> {
    let Some(a) = latest else {
        return Err(Cause::NoStatement);
    };
    kand(
        a.operating_cash_flow.map(|v| v > 0.0),
        a.operating_profit.map(|v| v > 0.0),
    )
    .ok_or(Cause::InputMissing)
}

/// Earnings yield = annual EPS ÷ the session close, the statement in the price's `currency`.
pub fn earnings_yield(
    latest: Option<&AnnualFacts>,
    close: Option<f64>,
    currency: &str,
) -> Reading<f64> {
    let Some(a) = latest else {
        return Err(Cause::NoStatement);
    };
    if a.currency != currency {
        return Err(Cause::CurrencyChange);
    }
    match (a.eps, close.filter(|c| c.is_finite() && *c > 0.0)) {
        (Some(eps), Some(close)) if eps.is_finite() => Ok(eps / close),
        (_, None) => Err(Cause::NoBar),
        _ => Err(Cause::InputMissing),
    }
}

#[cfg(test)]
mod tests {
    use stock_lake::analysis_schema::PERIOD_NUMBER_COLUMNS;

    use super::*;
    use crate::time::parse_date;

    fn day(text: &str) -> i32 {
        parse_date(text).expect("a date")
    }

    fn quarter_row(year: i32, q: i32, available: &str, op: f64, revenue: f64) -> PeriodRow {
        let mut values = vec![None; PERIOD_NUMBER_COLUMNS.len()];
        for (name, value) in [("operating_profit", op), ("revenue", revenue)] {
            let at = PERIOD_NUMBER_COLUMNS
                .iter()
                .position(|c| *c == name)
                .expect("a period column");
            values[at] = Some(value);
        }
        PeriodRow {
            instrument_id: "AAPL".into(),
            market: "US".into(),
            period: format!("{year} {q}Q"),
            period_type: "QUARTERLY".into(),
            fiscal_year: year,
            fiscal_quarter: Some(q),
            statement_scope: "CONSOLIDATED".into(),
            currency: "USD".into(),
            unit: 1,
            income_basis: Some("QUARTER_3M".into()),
            cash_flow_basis: Some("QUARTER_3M".into()),
            flow_receipt: None,
            cash_flow_derivation: None,
            coverage: 1.0,
            proxy_fields: Vec::new(),
            numbers: values,
            source_id: "sec_edgar_companyfacts".into(),
            source_revision: format!("sec:{year}{q}"),
            available_date: Some(day(available)),
            ingested_at_ns: 0,
            quality: "HEALTHY".into(),
            revision: 0,
        }
    }

    fn surprise_row(end: &str, stat: &str, value: f64, observed: &str, at_ns: i64) -> ConsensusRow {
        ConsensusRow {
            instrument_id: "AAPL".into(),
            market: "US".into(),
            kind: Kind::Surprise,
            period_kind: Some("FQ".into()),
            period_end: Some(day(end)),
            metric: "eps".into(),
            stat: stat.into(),
            firm: None,
            value: Some(value),
            text: None,
            observed_on: day(observed),
            available_at_ns: at_ns,
            source_id: "finnhub_earnings".into(),
            source_revision: "finnhub:test".into(),
            currency: Some("USD".into()),
            rule_version: "consensus.test".into(),
            computed_at_ns: at_ns,
        }
    }

    const DAY_NS: i64 = 86_400_000_000_000;

    /// The cause table and the enum agree; the field list holds every documented field once.
    #[test]
    fn the_story_tables_agree() {
        let mut codes: Vec<i64> = STORY_CAUSES.iter().map(|(c, _)| *c).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), STORY_CAUSES.len());
        for cause in Cause::ALL {
            assert_eq!(Cause::from_code(cause.code()), Some(cause));
        }
        let mut fields: Vec<&str> = STORY_FIELDS.to_vec();
        fields.sort_unstable();
        fields.dedup();
        assert_eq!(fields.len(), STORY_FIELDS.len());
        assert!(STORY_FIELDS.iter().all(|f| !f.contains("__")));
    }

    /// Every input reads only what was received by the session: a later statement, a later
    /// consensus read, a later filing or news item does not move a past reading.
    #[test]
    fn story_inputs_are_pit() {
        // earn_growth: the Q2 report is read from its receipt day, not before.
        let q2_25 = quarter_row(2025, 2, "2025-08-01", 100.0, 1_000.0);
        let q2_26 = quarter_row(2026, 2, "2026-07-31", 150.0, 1_200.0);
        let q1_26 = quarter_row(2026, 1, "2026-05-01", 90.0, 1_100.0);
        let q1_25 = quarter_row(2025, 1, "2025-05-02", 60.0, 1_000.0);
        let rows = vec![&q1_25, &q2_25, &q1_26, &q2_26];
        let before = earn_growth(&rows, day("2026-07-30"), i64::MAX);
        assert_eq!(before.period, Some((2026, 1)));
        assert!((before.oi_yoy_pct.expect("known") - 50.0).abs() < 1e-9);
        let after = earn_growth(&rows, day("2026-07-31"), i64::MAX);
        assert_eq!(after.period, Some((2026, 2)));
        assert_eq!(after.as_of, Some(day("2026-07-31")));
        assert!((after.oi_yoy_pct.expect("known") - 50.0).abs() < 1e-9);
        assert!((after.rev_yoy_pct.expect("known") - 20.0).abs() < 1e-9);
        assert_eq!(after.turnaround, Ok(false));
        // A loss a year before: the YoY is not defined, the turnaround decides.
        let loss = quarter_row(2025, 2, "2025-08-01", -10.0, 1_000.0);
        let turned = earn_growth(&[&loss, &q2_26], day("2026-08-01"), i64::MAX);
        assert_eq!(turned.oi_yoy_pct, Err(Cause::BaseNotPositive));
        assert_eq!(turned.turnaround, Ok(true));
        // earn_surprise: a read received after the cutoff is not seen.
        let at = day("2026-08-02") as i64 * DAY_NS;
        let actual = surprise_row("2026-06-30", "ACTUAL", 1.10, "2026-08-02", at);
        let estimate = surprise_row("2026-06-30", "ESTIMATE", 1.00, "2026-08-02", at);
        let old_a = surprise_row("2026-03-31", "ACTUAL", 0.90, "2026-05-02", at - 92 * DAY_NS);
        let old_e = surprise_row(
            "2026-03-31",
            "ESTIMATE",
            1.00,
            "2026-05-02",
            at - 92 * DAY_NS,
        );
        let rows = vec![&actual, &estimate, &old_a, &old_e];
        let seen = earn_surprise(&rows, day("2026-08-03"), at);
        assert_eq!(seen.period_end, Some(day("2026-06-30")));
        assert!((seen.surprise_pct.expect("known") - 10.0).abs() < 1e-9);
        let earlier = earn_surprise(&rows, day("2026-08-01"), at - DAY_NS);
        assert_eq!(earlier.period_end, Some(day("2026-03-31")));
        assert!((earlier.surprise_pct.expect("known") + 10.0).abs() < 1e-9);
        // The filing feeds: a filing after the session is outside every window.
        let sessions: Vec<i32> = [
            "2026-10-12",
            "2026-10-13",
            "2026-10-14",
            "2026-10-15",
            "2026-10-16",
        ]
        .iter()
        .copied()
        .map(day)
        .collect();
        let future = [Classified {
            day: day("2026-10-19"),
            severity: 30,
        }];
        let c = catalyst(&future, Ok(day("2026-07-01")), &sessions);
        assert_eq!((c.severity, c.count), (Ok(0), Some(0)));
        let (t, _) = treasury_buy(
            &[day("2026-10-19")],
            Ok(day("2026-07-01")),
            day("2026-10-16"),
        );
        assert_eq!(t, Ok(false));
        let a = adverse_clear(
            &[Classified {
                day: day("2026-10-19"),
                severity: -50,
            }],
            Ok(day("2026-01-01")),
            day("2026-10-16"),
        );
        assert_eq!(a.clear, Ok(true));
        // news: a day is counted once a read after it lists it - the read's own day is not.
        let as_of = day("2026-10-16");
        let reads: Vec<(i32, Option<i32>)> = (0..70).map(|k| (as_of - k, None)).collect();
        let counts = day_counts(&[as_of - 1, as_of], &covered_days(&reads, as_of));
        assert_eq!(count_windows(&counts, Some(as_of), as_of).0, Ok(1));
        // KR: a surprise needs an estimate made before the result's receipt.
        let annual = AnnualFacts {
            fiscal_year: 2025,
            available_date: day("2026-03-17"),
            currency: "KRW".into(),
            revenue: None,
            operating_profit: None,
            operating_cash_flow: None,
            revenue_yoy_pct: None,
            eps: Some(1_100.0),
        };
        let mut before = surprise_row("2025-12-31", "VALUE", 1_000.0, "2026-02-01", at);
        before.kind = Kind::Estimate;
        let mut after = before.clone();
        after.observed_on = day("2026-03-20");
        after.value = Some(500.0);
        let s = kr_surprise(&[&before, &after], Some(&annual), Some(at), as_of, at);
        assert!(
            (s.surprise_pct.expect("known") - 10.0).abs() < 1e-9,
            "the later estimate is not read"
        );
        let s = kr_surprise(&[&after], Some(&annual), Some(at), as_of, at);
        assert_eq!(s.surprise_pct, Err(Cause::EstimateHistoryShort));
        let s = kr_surprise(&[], Some(&annual), None, as_of, at);
        assert_eq!(s.surprise_pct, Err(Cause::SourceNotActive));
        // US Form 4: a trade after the session is not netted; a name with no filing is out of scope.
        let trades = [
            (as_of - 10, 1_000.0),
            (as_of - 3, -300.0),
            (as_of + 1, 5_000.0),
        ];
        assert_eq!(insider_net(Some(&trades), as_of), Ok(700.0));
        assert_eq!(insider_net(None, as_of), Err(Cause::OutOfScope));
    }

    #[test]
    fn catalyst_takes_the_strongest_decayed_filing_and_a_partial_feed_states_only_what_it_saw() {
        let sessions: Vec<i32> = [
            "2026-10-12",
            "2026-10-13",
            "2026-10-14",
            "2026-10-15",
            "2026-10-16",
        ]
        .iter()
        .copied()
        .map(day)
        .collect();
        let filings = [
            Classified {
                day: day("2026-10-12"),
                severity: 30,
            },
            Classified {
                day: day("2026-10-16"),
                severity: 20,
            },
            Classified {
                day: day("2026-10-15"),
                severity: -40,
            },
        ];
        // 30 × (5 − 4) / 5 = 6 < 20 × (5 − 0) / 5 = 20: the contract today wins.
        let c = catalyst(&filings, Err(Cause::SourceNotActive), &sessions);
        assert_eq!(
            (c.severity, c.age, c.count, c.as_of),
            (Ok(20), Some(0), Some(2), Some(day("2026-10-16")))
        );
        let none = catalyst(&[], Ok(day("2026-10-01")), &sessions);
        assert_eq!((none.severity, none.count), (Ok(0), Some(0)));
        let short = catalyst(&[], Ok(day("2026-10-14")), &sessions);
        assert_eq!(short.severity, Err(Cause::WindowShort));
        let inactive = catalyst(&[], Err(Cause::SourceNotActive), &sessions);
        assert_eq!(inactive.severity, Err(Cause::SourceNotActive));
    }

    /// Rule `2026-10-29.1` (lead, the US grade diagnosis): an 8-K 1.01 — with 9.01 or with 2.03 —
    /// is no positive, so a covered US name holding only such filings in the window has a known 0
    /// catalyst (count 0), never the +20 it read before; an offering or a 3.02 is still the adverse
    /// filing it was.
    #[test]
    fn a_us_material_agreement_is_no_catalyst() {
        let sessions: Vec<i32> = [
            "2026-10-12",
            "2026-10-13",
            "2026-10-14",
            "2026-10-15",
            "2026-10-16",
        ]
        .iter()
        .copied()
        .map(day)
        .collect();
        let filed = us_classified([
            (day("2026-10-15"), "8-K:1.01,9.01"),
            (day("2026-10-16"), "8-K:1.01,2.03"),
            (day("2026-10-16"), "8-K:1.01,2.03,9.01"),
        ]);
        assert_eq!(filed, Vec::new());
        let c = catalyst(&filed, Ok(day("2026-10-01")), &sessions);
        assert_eq!(
            (c.severity, c.count, c.as_of),
            (Ok(0), Some(0), Some(day("2026-10-16")))
        );
        assert_eq!(
            us_classified([
                (day("2026-10-14"), "8-K:1.01,3.02"),
                (day("2026-10-14"), "424B5:"),
            ]),
            [
                Classified {
                    day: day("2026-10-14"),
                    severity: -40,
                },
                Classified {
                    day: day("2026-10-14"),
                    severity: -40,
                },
            ]
        );
    }

    /// [`news_windows`] over the item counts (`news_activity`'s `recent_items` / `base_items`).
    fn count_windows(
        counts: &BTreeMap<i32, i64>,
        newest: Option<i32>,
        as_of: i32,
    ) -> (Reading<i64>, Reading<i64>, Option<i32>) {
        let days: BTreeMap<i32, Option<i64>> = counts.iter().map(|(d, n)| (*d, Some(*n))).collect();
        news_windows(&days, newest, as_of, Cause::InputMissing, 0, |a, b| a + b)
    }

    /// The days a read covers, and the windows over them: every day counted, each window on its
    /// own; a hole, a short history, a stale or missing read are named.
    #[test]
    fn news_counts_and_coverage() {
        let as_of = day("2026-10-16");
        let daily: Vec<(i32, Option<i32>)> = (0..70).map(|k| (as_of - k, None)).collect();
        let covered = covered_days(&daily, as_of);
        assert_eq!(covered.first().copied(), Some(news_window_start(as_of)));
        assert_eq!(covered.last().copied(), Some(as_of - 1));
        // 6 items in the 3 days before the newest read, 8 in the 15 before them.
        let mut published = vec![
            as_of - 1,
            as_of - 1,
            as_of - 2,
            as_of - 2,
            as_of - 3,
            as_of - 3,
        ];
        published.extend((4..64).step_by(2).map(|k| as_of - k));
        let n = count_windows(&day_counts(&published, &covered), Some(as_of), as_of);
        assert_eq!(n, (Ok(6), Ok(8), Some(as_of)));
        // Three days without a read inside the base window leave a day uncovered.
        let holed: Vec<(i32, Option<i32>)> = daily
            .iter()
            .copied()
            .filter(|(d, _)| !(as_of - 12..=as_of - 10).contains(d))
            .collect();
        let n = count_windows(
            &day_counts(&published, &covered_days(&holed, as_of)),
            Some(as_of),
            as_of,
        );
        assert_eq!((n.0, n.1), (Ok(6), Err(Cause::ReadGap)));
        // Reads of the last 10 days only (the collection begun 10 days ago).
        let short: Vec<(i32, Option<i32>)> = (0..10).map(|k| (as_of - k, None)).collect();
        let n = count_windows(
            &day_counts(&published, &covered_days(&short, as_of)),
            Some(as_of),
            as_of,
        );
        assert_eq!((n.0, n.1), (Ok(6), Err(Cause::NewsCountHistoryShort)));
        // The newest read two days old.
        let n = count_windows(&day_counts(&published, &covered), Some(as_of - 2), as_of);
        assert_eq!(n.0, Err(Cause::ReadStale));
        assert_eq!(
            count_windows(&BTreeMap::new(), None, as_of).0,
            Err(Cause::NotInCoverage)
        );
        // A US read asks a window: one read of the last 70 days covers it.
        let one = covered_days(&[(as_of, Some(as_of - 70))], as_of);
        assert_eq!(
            count_windows(&day_counts(&published, &one), Some(as_of), as_of).1,
            Ok(8)
        );
    }

    /// The tone windows: each read on its own; a day counted without its tone is named, not 0.
    #[test]
    fn news_tone_windows() {
        let as_of = day("2026-10-16");
        let daily: Vec<(i32, Option<i32>)> = (0..70).map(|k| (as_of - k, None)).collect();
        let covered = covered_days(&daily, as_of);
        let published = [
            (as_of - 1, Tone::Good),
            (as_of - 1, Tone::Bad),
            (as_of - 2, Tone::Bad),
            (as_of - 3, Tone::Neutral),
            (as_of - 10, Tone::Good),
            (as_of + 1, Tone::Good),
        ];
        let tones = day_tones(&published, &covered);
        assert_eq!(tones.get(&(as_of - 4)), Some(&ToneCounts::default()));
        let days: BTreeMap<i32, Option<ToneCounts>> =
            tones.into_iter().map(|(d, c)| (d, Some(c))).collect();
        let t = news_tone(&days, Some(as_of), as_of);
        assert_eq!(
            t.recent,
            Ok(ToneCounts {
                good: 1,
                bad: 2,
                neutral: 1
            })
        );
        assert_eq!(t.recent.map(|c| c.tone()), Ok(Tone::Bad));
        assert_eq!(
            t.base,
            Ok(ToneCounts {
                good: 1,
                bad: 0,
                neutral: 0
            })
        );
        // Base days counted without their tone: the recent tone stands.
        let mut older = days.clone();
        for d in (as_of - 18)..(as_of - 10) {
            older.insert(d, None);
        }
        let t = news_tone(&older, Some(as_of), as_of);
        assert!(t.recent.is_ok());
        assert_eq!(t.base, Err(Cause::NewsToneHistoryShort));
        // Only the last 10 days counted.
        let short: BTreeMap<i32, Option<ToneCounts>> = days
            .iter()
            .filter(|(d, _)| **d >= as_of - 10)
            .map(|(d, c)| (*d, *c))
            .collect();
        let t = news_tone(&short, Some(as_of), as_of);
        assert!(t.recent.is_ok());
        assert_eq!(t.base, Err(Cause::NewsCountHistoryShort));
        assert_eq!(
            news_tone(&days, Some(as_of - 2), as_of).recent,
            Err(Cause::ReadStale)
        );
        let mut holed = days.clone();
        holed.remove(&(as_of - 2));
        assert_eq!(
            news_tone(&holed, Some(as_of), as_of).recent,
            Err(Cause::ReadGap)
        );
    }

    #[test]
    fn theme_rank_and_basket_return() {
        // Half the weight known: the basket is read.
        assert_eq!(basket_return(&[(500, Some(0.10)), (500, None)]), Some(0.10));
        assert_eq!(basket_return(&[(400, Some(0.10)), (600, None)]), None);
        let returns = [Some(0.20), Some(0.05), None, Some(-0.03)];
        let lead = theme_lead(&[(1, 300), (0, 120)], &returns);
        assert_eq!(lead.themes, 2);
        assert_eq!(lead.top_pct, Ok(0.0));
        assert!((lead.ret20_pct.expect("known") - 20.0).abs() < 1e-9);
        assert_eq!(lead.weight_bp, Some(120));
        let low = theme_lead(&[(3, 50)], &returns);
        assert!((low.top_pct.expect("known") - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(theme_lead(&[], &returns).top_pct, Err(Cause::NotInTheme));
        assert_eq!(
            theme_lead(&[(2, 10)], &returns).top_pct,
            Err(Cause::BasketReturnUnknown)
        );
    }

    #[test]
    fn smart_money_and_ud_ratio() {
        let mut nets: Vec<Reading<f64>> = vec![Ok(-1.0); 15];
        nets.extend([Ok(2.0), Ok(3.0), Ok(-1.0), Ok(4.0), Ok(5.0)]);
        let s = smart_money(&nets, Some(100.0));
        assert!((s.net5_adv_pct.expect("known") - 13.0).abs() < 1e-9);
        assert!((s.net20_adv_pct.expect("known") - (13.0 - 15.0)).abs() < 1e-9);
        assert_eq!(s.streak, Ok(2));
        let mut holed = nets.clone();
        holed[19] = Err(Cause::FlowNotIngested);
        let h = smart_money(&holed, Some(100.0));
        assert_eq!(h.net5_adv_pct, Err(Cause::FlowNotIngested));
        assert_eq!(h.streak, Err(Cause::FlowNotIngested));
        assert_eq!(
            smart_money(&nets, None).net5_adv_pct,
            Err(Cause::AdvUnknown)
        );
        // 51 closes rising on even bars: up volume 2 × 25, down volume 1 × 25.
        let close: Vec<f64> = (0..=UD_BARS)
            .map(|i| if i % 2 == 0 { 10.0 } else { 9.0 })
            .collect();
        let volume: Vec<f64> = (0..=UD_BARS)
            .map(|i| if i % 2 == 0 { 2.0 } else { 1.0 })
            .collect();
        assert!((ud_ratio(&close, &volume).expect("known") - 2.0).abs() < 1e-9);
        assert_eq!(
            ud_ratio(&close[1..], &volume[1..]),
            Err(Cause::D1HistoryShort)
        );
        let flat = vec![10.0; UD_BARS + 1];
        assert_eq!(ud_ratio(&flat, &volume), Err(Cause::NoDownVolume));
    }

    #[test]
    fn quality_legs() {
        let a = AnnualFacts {
            fiscal_year: 2025,
            available_date: day("2026-03-15"),
            currency: "KRW".into(),
            revenue: Some(100.0),
            operating_profit: Some(10.0),
            operating_cash_flow: None,
            revenue_yoy_pct: None,
            eps: Some(500.0),
        };
        assert_eq!(cash_quality(Some(&a)), Err(Cause::InputMissing));
        let loss = AnnualFacts {
            operating_profit: Some(-1.0),
            ..a.clone()
        };
        assert_eq!(cash_quality(Some(&loss)), Ok(false));
        assert_eq!(earnings_yield(Some(&a), Some(10_000.0), "KRW"), Ok(0.05));
        assert_eq!(
            earnings_yield(Some(&a), Some(10.0), "USD"),
            Err(Cause::CurrencyChange)
        );
        assert_eq!(earnings_yield(Some(&a), None, "KRW"), Err(Cause::NoBar));
    }
}
