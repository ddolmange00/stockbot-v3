//! The junk hard filter's verdicts (`plan/impl/FLOW-1018.md` §1-1, T1.1 · T4.10): eight
//! independent rules J1–J8, each a definition of "junk" on its own (not an AND chain), judged
//! from the full lake history by `stock-analysis screen-inputs` (family `junk`) and published as
//! features set [`SET_JUNK`] for the runner's first filter to read (the judging is the universe
//! gate's, T1.1 — nothing here excludes anything).
//!
//! # Rows (`scrin_junk__<field>`, instrument scope, `feature_version` [`FEATURE_VERSION`])
//!
//! | field | kind | value |
//! |---|---|---|
//! | `session` | QTY | the market session judged, `YYYYMMDD` — the run's anchor: every other row of the run has its `ts_ns` |
//! | `rule` | QTY | [`JUNK_RULE_CODE`] (= [`JUNK_RULE`]) |
//! | `j<n>` (n = 1…8) | QTY | `1` the rule holds (junk), `0` it does not; a `MISSING` row = unjudged — never pass, never fail |
//! | `j<n>_cause` | QTY | always: a [`JUNK_CAUSES`] code — why it holds, why not, or why it could not be judged |
//! | `j<n>_as_of` | QTY | `YYYYMMDD` of the newest input the verdict read (statement receipt day, filing day, bar session); absent when it read none |
//!
//! An unjudged rule's record code is [`unjudged_code`] (`JUNK_J3_UNJUDGED:WINDOW_SHORT`); a rule
//! that holds is recorded as its [`RULES`] code (`JUNK_DILUTION_REPEAT`).
//!
//! # The rules ([U] = unmeasured priors, FLOW-1018 §1-1's table)
//!
//! | rule | holds when | passes when | KR inputs | US inputs |
//! |---|---|---|---|---|
//! | J1 적자 비성장 | both of the last two fiscal years have operating profit ≤ 0 or operating cash flow ≤ 0, **and** the latest year's revenue grew < [`J1_GROWTH_EXEMPT_PCT`] % | a year with both > 0, or revenue growth ≥ 20 % (the small-growth exemption) | `fundamental_periods` annual | same (SEC companyfacts) |
//! | J2 자본잠식 | KR: total equity < capital stock (partial impairment) · US: total equity ≤ 0 **and** the latest annual operating profit ≤ 0 | KR equity ≥ capital stock · US equity > 0, or ≤ 0 with an operating profit (a buyback's negative equity) | latest period's balance | same |
//! | J3 희석 반복 | KR: ≥ [`J3_MIN_FILINGS`] rights / CB / BW / EB decisions in [`J3_WINDOW_MONTHS`] months (bonus issues excluded), or listed shares +[`J3_KR_SHARES_GROWTH`] over them · US ([`j3_us`], lead decision 10-18): dei shares outstanding +[`J3_US_SHARES_YOY`] in 12 months, **or** (≥ 3 offerings — S-1 · S-3 · F-1 · F-3 · 424B1 · 424B3 · 424B4 · 424B5 — plus 8-K 3.02 in 24 months **and** dei shares +[`J3_US_OFFERING_SHARES_GROWTH`] over those 24 months; a count alone never decides: 424B5 and the shelves also carry debt takedowns) | neither, both judged | DS005 decisions · `listed_shares` | `sec_facts.v1` dei · `sec_filings.v1` |
//! | J4 지정 이력 | a 관리 · 투자위험 · 투자경고 designation or a 불성실공시법인 designation in [`J4_WINDOW_MONTHS`] months · US an 8-K 3.01 whose text reads a deficiency or delisting notice (the 8-K events' `item_301`; a 3.01 not read is `LISTING_NOTICE_UNREAD`) | a source covering the window shows none | `kr_status` history · DART titles | `sec_filings.v1` · `events` `sec_edgar` |
//! | J5 감사 이상 | an audit qualification / adverse opinion / disclaimer in 24 months · US 8-K 4.02 | as J4 | DART titles | `sec_filings.v1` |
//! | J6 지배권 변경 | KR ≥ [`J6_KR_MIN_FILINGS`] 최대주주변경 filings in 24 months — one event, one filing: a title naming 수반 · 계약 · 담보 (the contract or pledge that leads to a change) is not counted, nor a large-holding report (`screen_sources::control_change_title`) · US ≥ 1 8-K 5.01 (`control_change`) | as J4 | DART titles | `sec_filings.v1` |
//! | J7 장기 열화 | the 756-session drawdown ≤ [`D3F_DD_BOUND`] **and** the latest annual operating profit is not above the year before | a shallower drawdown, or an improving operating profit (a recovery) | D1 view (`selection::drawdown_at`) + annual | same |
//! | J8 형태 | penny (KR close < ₩1,000 · US < $1) or SPAC (KR name contains 스팩 · US SIC 6770 or a name with "Acquisition Corp") | price at or over the floor and not a SPAC | D1 close · name | D1 close · name (the symbol directory's, else the filer's) · SIC of the filer's latest `sec_filers.v1` read (`SIC_NOT_STATED`, `SEC_FILER_NOT_READ`) |
//!
//! # Unknown is never pass or fail
//!
//! Every rule is three-valued ([`kand`] / [`kor`] over `Option<bool>`): a leg that cannot be read
//! decides nothing, and the rule is unjudged unless a known leg already decides it (J1 with a
//! profitable latest year passes whatever the year before says; J3 with three decisions holds
//! whatever the share count says). A filing count holds as soon as the filings seen reach the
//! threshold (a partial feed only under-counts), but passes only over a feed that covers the whole
//! window ([`Coverage::Since`] at or before the window's first day) — a shorter feed is
//! `WINDOW_SHORT`, an empty one `SOURCE_NOT_ACTIVE`; a US filer's list counts only when its latest
//! `sec_filers` read reaches back to the window's start within 8 days of the cutoff
//! (`sec_filings::window_read`: `SEC_FILER_NOT_READ` · `SEC_LIST_WINDOW_SHORT` ·
//! `SEC_FILER_READ_STALE`).
//!
//! # Point in time
//!
//! Every input is the one knowable at the judged session: a statement filed by it
//! (`available_date ≤ session`, the receipt day — a date-only receipt counts from the next
//! session) and ingested by the run's cutoff ([`crate::selection::pick_annual`], the
//! `scrin_select` rule); a filing received by it; a bar of it or before.

use chrono::Months;
use stock_domain::market::MarketId;

use crate::selection::{D3F_DD_BOUND, pick_annual, receipt_of};
use crate::staging::PeriodRow;
use crate::time::{date_of, date32};

/// Feature set.
pub const SET_JUNK: &str = "scrin_junk";
/// Rule version of the eight rules (definitions, thresholds, causes).
pub const JUNK_RULE: &str = "junk.2026-10-18.1";
/// [`JUNK_RULE`] as the `rule` row's number (`YYYYMMDD` × 100 + the day's revision).
pub const JUNK_RULE_CODE: i64 = 2_026_101_801;
/// `feature_version` of every row of the set.
pub const FEATURE_VERSION: &str = "1.0.0";

/// The rules in order: (field, the record code of a rule that holds — `stock-reasons`
/// `universe.toml`, FLOW-1018 §1-1 "사유 코드").
pub const RULES: [(&str, &str); 8] = [
    ("j1", "JUNK_LOSS_NO_GROWTH"),
    ("j2", "JUNK_CAPITAL_IMPAIRED"),
    ("j3", "JUNK_DILUTION_REPEAT"),
    ("j4", "JUNK_DESIGNATION_HISTORY"),
    ("j5", "JUNK_AUDIT"),
    ("j6", "JUNK_CONTROL_CHANGE"),
    ("j7", "JUNK_LONG_DECAY"),
    ("j8", "JUNK_PENNY_OR_SPAC"),
];

/// Every field of the set (`scrin_junk__<field>`), the reader's list.
pub const JUNK_FIELDS: [&str; 26] = [
    "session", "rule", "j1", "j1_cause", "j1_as_of", "j2", "j2_cause", "j2_as_of", "j3",
    "j3_cause", "j3_as_of", "j4", "j4_cause", "j4_as_of", "j5", "j5_cause", "j5_as_of", "j6",
    "j6_cause", "j6_as_of", "j7", "j7_cause", "j7_as_of", "j8", "j8_cause", "j8_as_of",
];

/// J1's growth exemption: latest revenue YoY at or over this, percent [U].
pub const J1_GROWTH_EXEMPT_PCT: f64 = 20.0;
/// J3's window, months.
pub const J3_WINDOW_MONTHS: u32 = 24;
/// J3: dilutive decisions in the window that hold the rule [U].
pub const J3_MIN_FILINGS: usize = 3;
/// J3 KR: listed shares growth over the window that holds the rule (+30 %) [U].
pub const J3_KR_SHARES_GROWTH: f64 = 0.30;
/// J3 US: shares outstanding growth over 12 months that holds the rule (+20 %) [U].
pub const J3_US_SHARES_YOY: f64 = 0.20;
/// J3 US: the shares leg's window, months.
pub const J3_US_SHARES_MONTHS: u32 = 12;
/// J3 US: the dei share growth over the offerings' 24 months that the offering count needs beside
/// it (+10 %, lead decision 10-18) [U].
pub const J3_US_OFFERING_SHARES_GROWTH: f64 = 0.10;
/// J4's window, months.
pub const J4_WINDOW_MONTHS: u32 = 12;
/// J5's window, months.
pub const J5_WINDOW_MONTHS: u32 = 24;
/// J6's window, months.
pub const J6_WINDOW_MONTHS: u32 = 24;
/// J6 KR: largest-holder changes in the window that hold the rule [U].
pub const J6_KR_MIN_FILINGS: usize = 2;
/// J6 US: 8-K 5.01 filings in the window that hold the rule.
pub const J6_US_MIN_FILINGS: usize = 1;
/// J8 KR penny floor, won (the research population's `selection::MIN_PRICE`).
pub const J8_KR_MIN_PRICE: f64 = 1_000.0;
/// J8 US penny floor, dollars (Nasdaq 5450(a)(1) · NYSE 802.01C minimum bid).
pub const J8_US_MIN_PRICE: f64 = 1.0;
/// J8 US: the SIC code of a blank-check company.
pub const SPAC_SIC: u32 = 6770;

/// The cause codes of the `j<n>_cause` rows: `(code, name)`. 1–19 = why a rule holds, 20–39 =
/// why it does not, 40– = why it could not be judged.
pub const JUNK_CAUSES: [(i64, &str); 41] = [
    (1, "LOSS_TWO_YEARS_NO_GROWTH"),
    (2, "EQUITY_BELOW_CAPITAL_STOCK"),
    (3, "NEGATIVE_EQUITY_OPERATING_LOSS"),
    (4, "DILUTION_FILINGS"),
    (5, "SHARES_GROWTH"),
    (6, "DESIGNATION_OBSERVED"),
    (7, "DESIGNATION_FILING"),
    (8, "AUDIT_FILING"),
    (9, "CONTROL_CHANGES"),
    (10, "LONG_DECAY_NO_IMPROVEMENT"),
    (11, "PENNY"),
    (12, "SPAC_NAME"),
    (13, "SPAC_SIC"),
    (20, "PROFITABLE_YEAR"),
    (21, "GROWTH_EXEMPT"),
    (22, "EQUITY_AT_OR_ABOVE_CAPITAL_STOCK"),
    (23, "POSITIVE_EQUITY"),
    (24, "NEGATIVE_EQUITY_OPERATING_PROFIT"),
    (25, "UNDER_THRESHOLD_IN_WINDOW"),
    (26, "NO_DEEP_DRAWDOWN"),
    (27, "OPERATING_PROFIT_IMPROVING"),
    (28, "PRICE_AND_FORM_OK"),
    (40, "NO_STATEMENT"),
    (41, "ANNUAL_SHORT"),
    (42, "INPUT_MISSING"),
    (43, "CURRENCY_CHANGE"),
    (44, "WINDOW_SHORT"),
    (45, "SHARES_WINDOW_SHORT"),
    (46, "SHARE_ACTION_IN_WINDOW"),
    (47, "SHARES_START_MISSING"),
    (48, "D1_HISTORY_SHORT"),
    (49, "SERIES_CUT"),
    (50, "NO_BAR"),
    (51, "NAME_MISSING"),
    (52, "SOURCE_NOT_ACTIVE"),
    (53, "SEC_FILER_NOT_READ"),
    (54, "SEC_LIST_WINDOW_SHORT"),
    (55, "SEC_FILER_READ_STALE"),
    (56, "DEI_HISTORY_SHORT"),
    (57, "LISTING_NOTICE_UNREAD"),
    (58, "SIC_NOT_STATED"),
];

/// Why a verdict is what it is ([`JUNK_CAUSES`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cause {
    /// J1 holds.
    LossTwoYearsNoGrowth,
    /// J2 holds (KR).
    EquityBelowCapital,
    /// J2 holds (US).
    NegativeEquityOperatingLoss,
    /// J3 holds on the filings.
    DilutionFilings,
    /// J3 holds on the share count.
    SharesGrowth,
    /// J4 holds on a designation the exchange status showed.
    DesignationObserved,
    /// J4 holds on a designation filing.
    DesignationFiling,
    /// J5 holds.
    AuditFiling,
    /// J6 holds.
    ControlChanges,
    /// J7 holds.
    LongDecayNoImprovement,
    /// J8 holds on the price.
    Penny,
    /// J8 holds on the name.
    SpacName,
    /// J8 holds on the SIC code.
    SpacSic,
    /// J1 passes: a year with operating profit and operating cash flow both positive.
    Profitable,
    /// J1 passes: revenue grew at least the exemption.
    GrowthExempt,
    /// J2 passes (KR).
    EquityAtOrAboveCapital,
    /// J2 passes (US): positive equity.
    PositiveEquity,
    /// J2 passes (US): negative equity beside an operating profit (buybacks).
    BuybackNegativeEquity,
    /// J3–J6 pass: fewer than the threshold over a window the feed covers.
    UnderThreshold,
    /// J7 passes: the drawdown is shallower than the bound.
    NoDeepDrawdown,
    /// J7 passes: the operating profit improved.
    ProfitImproving,
    /// J8 passes.
    PriceAndFormOk,
    /// No statement known.
    NoStatement,
    /// The year before the latest is not known.
    AnnualShort,
    /// A value the rule needs is missing.
    InputMissing,
    /// The two years are in different currencies.
    CurrencyChange,
    /// The filing feed starts inside the window.
    WindowShort,
    /// The share-count history starts inside the window.
    SharesWindowShort,
    /// A split, consolidation, bonus issue, reduction, merger or spin-off inside the share window.
    ShareActionInWindow,
    /// The share history covers the window but has no observation of this name at its start.
    SharesStartMissing,
    /// Fewer bars than the drawdown needs.
    D1HistoryShort,
    /// A price cut inside the drawdown window.
    SeriesCut,
    /// No bar at or before the session.
    NoBar,
    /// No name known.
    NameMissing,
    /// The source has nothing committed (the dataset is not collected yet).
    SourceNotActive,
    /// No `sec_filers` read of the filer by the cutoff (`sec_filings::CAUSE_NOT_READ`).
    SecFilerNotRead,
    /// The filer's list was not read back to the window's start (`sec_filings::CAUSE_WINDOW_SHORT`).
    SecListWindowShort,
    /// The filer's latest read is more than 8 days before the cutoff (`sec_filings::CAUSE_READ_STALE`).
    SecFilerReadStale,
    /// The dei shares-outstanding history has no observation a window back.
    DeiHistoryShort,
    /// An 8-K 3.01 whose text was not read: a deficiency cannot be told from a transfer.
    ListingNoticeUnread,
    /// The filer's read states no SIC code.
    SicNotStated,
}

impl Cause {
    /// Every cause, in [`JUNK_CAUSES`] order.
    pub const ALL: [Cause; 41] = [
        Cause::LossTwoYearsNoGrowth,
        Cause::EquityBelowCapital,
        Cause::NegativeEquityOperatingLoss,
        Cause::DilutionFilings,
        Cause::SharesGrowth,
        Cause::DesignationObserved,
        Cause::DesignationFiling,
        Cause::AuditFiling,
        Cause::ControlChanges,
        Cause::LongDecayNoImprovement,
        Cause::Penny,
        Cause::SpacName,
        Cause::SpacSic,
        Cause::Profitable,
        Cause::GrowthExempt,
        Cause::EquityAtOrAboveCapital,
        Cause::PositiveEquity,
        Cause::BuybackNegativeEquity,
        Cause::UnderThreshold,
        Cause::NoDeepDrawdown,
        Cause::ProfitImproving,
        Cause::PriceAndFormOk,
        Cause::NoStatement,
        Cause::AnnualShort,
        Cause::InputMissing,
        Cause::CurrencyChange,
        Cause::WindowShort,
        Cause::SharesWindowShort,
        Cause::ShareActionInWindow,
        Cause::SharesStartMissing,
        Cause::D1HistoryShort,
        Cause::SeriesCut,
        Cause::NoBar,
        Cause::NameMissing,
        Cause::SourceNotActive,
        Cause::SecFilerNotRead,
        Cause::SecListWindowShort,
        Cause::SecFilerReadStale,
        Cause::DeiHistoryShort,
        Cause::ListingNoticeUnread,
        Cause::SicNotStated,
    ];

    /// Its `j<n>_cause` code.
    pub fn code(self) -> i64 {
        let at = Cause::ALL.iter().position(|c| *c == self).unwrap_or(0);
        JUNK_CAUSES[at].0
    }

    /// Its name.
    pub fn name(self) -> &'static str {
        let at = Cause::ALL.iter().position(|c| *c == self).unwrap_or(0);
        JUNK_CAUSES[at].1
    }

    /// The cause of a code.
    pub fn from_code(code: i64) -> Option<Cause> {
        JUNK_CAUSES
            .iter()
            .position(|(c, _)| *c == code)
            .map(|at| Cause::ALL[at])
    }
}

/// The record code of rule `n` (1–8) unjudged for `cause` (`JUNK_J3_UNJUDGED:WINDOW_SHORT`).
pub fn unjudged_code(n: usize, cause: Cause) -> String {
    format!("JUNK_J{n}_UNJUDGED:{}", cause.name())
}

/// One rule's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// `Some(true)` the rule holds, `Some(false)` it does not, `None` unjudged.
    pub hit: Option<bool>,
    /// Why.
    pub cause: Cause,
    /// The newest input day read (`Date32`).
    pub as_of: Option<i32>,
}

impl Verdict {
    /// Holds.
    pub const fn holds(cause: Cause, as_of: Option<i32>) -> Verdict {
        Verdict {
            hit: Some(true),
            cause,
            as_of,
        }
    }

    /// Does not hold.
    pub const fn passes(cause: Cause, as_of: Option<i32>) -> Verdict {
        Verdict {
            hit: Some(false),
            cause,
            as_of,
        }
    }

    /// Unjudged.
    pub const fn unjudged(cause: Cause, as_of: Option<i32>) -> Verdict {
        Verdict {
            hit: None,
            cause,
            as_of,
        }
    }
}

/// Kleene AND: false if either is false, true if both are true, else unknown.
pub const fn kand(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

/// Kleene OR: true if either is true, false if both are false, else unknown.
pub const fn kor(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

/// The later of two days.
fn later(a: Option<i32>, b: Option<i32>) -> Option<i32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// The day `months` calendar months before `day` (`Date32`).
pub fn months_before(day: i32, months: u32) -> Option<i32> {
    date_of(day)?
        .checked_sub_months(Months::new(months))
        .map(date32)
}

// ── statements ──────────────────────────────────────────────────────────────

/// One fiscal year's annual statement as the rules read it.
#[derive(Clone, Debug, PartialEq)]
pub struct AnnualFacts {
    /// Fiscal year.
    pub fiscal_year: i32,
    /// Receipt day (`Date32`).
    pub available_date: i32,
    /// The amounts' currency.
    pub currency: String,
    /// Revenue.
    pub revenue: Option<f64>,
    /// Operating profit.
    pub operating_profit: Option<f64>,
    /// Operating cash flow.
    pub operating_cash_flow: Option<f64>,
    /// The source's own revenue YoY, percent (its comparative column).
    pub revenue_yoy_pct: Option<f64>,
    /// EPS.
    pub eps: Option<f64>,
}

/// Fiscal year `year`'s (the newest known when `None`) annual statement of one name at `as_of` /
/// `cutoff_ns` ([`pick_annual`], any currency).
pub fn annual_facts(
    rows: &[&PeriodRow],
    as_of: i32,
    cutoff_ns: i64,
    year: Option<i32>,
) -> Option<AnnualFacts> {
    let pick = pick_annual(rows, as_of, cutoff_ns, None, year)?;
    Some(AnnualFacts {
        fiscal_year: pick.fiscal_year,
        available_date: pick.available_date,
        currency: pick.currency().to_string(),
        revenue: pick.field("revenue"),
        operating_profit: pick.field("operating_profit"),
        operating_cash_flow: pick.field("operating_cash_flow"),
        revenue_yoy_pct: pick.field("revenue_yoy_pct"),
        eps: pick.field("eps"),
    })
}

/// The newest annual statement and the one of the fiscal year before it.
pub fn annual_pair(
    rows: &[&PeriodRow],
    as_of: i32,
    cutoff_ns: i64,
) -> (Option<AnnualFacts>, Option<AnnualFacts>) {
    let latest = annual_facts(rows, as_of, cutoff_ns, None);
    let prior = latest
        .as_ref()
        .and_then(|l| annual_facts(rows, as_of, cutoff_ns, Some(l.fiscal_year - 1)));
    (latest, prior)
}

/// The balance a name is judged on for J2.
#[derive(Clone, Debug, PartialEq)]
pub struct Balance {
    /// Fiscal year of the period.
    pub fiscal_year: i32,
    /// Quarter of the period (4 = the annual statement).
    pub quarter: i32,
    /// Receipt day (`Date32`).
    pub available_date: i32,
    /// Total equity.
    pub total_equity: Option<f64>,
    /// Capital stock (KR 자본금).
    pub capital_stock: Option<f64>,
}

/// A period's quarter: the fiscal quarter, 4 for the annual statement.
pub fn quarter(r: &PeriodRow) -> i32 {
    if r.period_type == "ANNUAL" {
        4
    } else {
        r.fiscal_quarter.unwrap_or(0)
    }
}

/// One period's rows a name is read on (any period kind — the [`pick_annual`] rule over the
/// periods `accept` admits).
#[derive(Clone, Debug, PartialEq)]
pub struct PeriodPick<'a> {
    /// Fiscal year.
    pub fiscal_year: i32,
    /// Quarter ([`quarter`]: 4 = the annual statement).
    pub quarter: i32,
    /// Receipt day (`Date32`).
    pub available_date: i32,
    /// The rows of that receipt, input order.
    pub rows: Vec<&'a PeriodRow>,
}

impl PeriodPick<'_> {
    /// The first of the receipt's rows that states `name`.
    pub fn field(&self, name: &str) -> Option<f64> {
        self.rows.iter().find_map(|r| r.number(name))
    }

    /// The amounts' currency (the first row's).
    pub fn currency(&self) -> &str {
        self.rows.first().map_or("", |r| r.currency.as_str())
    }
}

/// The period `(fiscal year, quarter)` (the newest one `accept` admits when `None`) of one name
/// filed by `as_of` and ingested by `cutoff_ns`: consolidated before separate, the latest receipt
/// of that period, its rows read field by field (the [`pick_annual`] rule).
pub fn pick_period<'a>(
    rows: &[&'a PeriodRow],
    as_of: i32,
    cutoff_ns: i64,
    accept: &dyn Fn(&PeriodRow) -> bool,
    period: Option<(i32, i32)>,
) -> Option<PeriodPick<'a>> {
    let known: Vec<&'a PeriodRow> = rows
        .iter()
        .copied()
        .filter(|r| {
            r.ingested_at_ns <= cutoff_ns
                && r.available_date.is_some_and(|d| d <= as_of)
                && matches!(r.statement_scope.as_str(), "CONSOLIDATED" | "SEPARATE")
                && accept(*r)
        })
        .collect();
    let period = match period {
        Some(period) => period,
        None => known.iter().map(|r| (r.fiscal_year, quarter(r))).max()?,
    };
    let in_period: Vec<&'a PeriodRow> = known
        .into_iter()
        .filter(|r| (r.fiscal_year, quarter(r)) == period)
        .collect();
    let scope = if in_period
        .iter()
        .any(|r| r.statement_scope == "CONSOLIDATED")
    {
        "CONSOLIDATED"
    } else {
        "SEPARATE"
    };
    let scoped: Vec<&'a PeriodRow> = in_period
        .into_iter()
        .filter(|r| r.statement_scope == scope)
        .collect();
    let latest = scoped
        .iter()
        .map(|r| (r.available_date.unwrap_or(i32::MIN), receipt_of(r)))
        .max()?;
    let same: Vec<&'a PeriodRow> = scoped
        .into_iter()
        .filter(|r| (r.available_date.unwrap_or(i32::MIN), receipt_of(r)) == latest)
        .collect();
    Some(PeriodPick {
        fiscal_year: period.0,
        quarter: period.1,
        available_date: latest.0,
        rows: same,
    })
}

/// The newest period's balance (annual or quarterly — the annual statement is the fourth
/// quarter, [`pick_period`] over every period kind).
pub fn latest_balance(rows: &[&PeriodRow], as_of: i32, cutoff_ns: i64) -> Option<Balance> {
    let pick = pick_period(rows, as_of, cutoff_ns, &|_| true, None)?;
    Some(Balance {
        fiscal_year: pick.fiscal_year,
        quarter: pick.quarter,
        available_date: pick.available_date,
        total_equity: pick.field("total_equity"),
        capital_stock: pick.field("capital_stock"),
    })
}

/// Whether the latest year's revenue grew at least [`J1_GROWTH_EXEMPT_PCT`] over `prior`'s: from
/// the two statements in one currency (a non-positive base: grown when the latest is positive),
/// else the latest statement's own YoY column; `None` when neither is known.
fn revenue_grew(latest: &AnnualFacts, prior: Option<&AnnualFacts>) -> Option<bool> {
    let computed = prior.and_then(|p| match (latest.revenue, p.revenue) {
        (Some(now), Some(base)) if p.currency == latest.currency => Some(if base > 0.0 {
            (now / base - 1.0) * 100.0 >= J1_GROWTH_EXEMPT_PCT
        } else {
            now > 0.0
        }),
        _ => None,
    });
    computed.or_else(|| {
        latest
            .revenue_yoy_pct
            .filter(|p| p.is_finite())
            .map(|p| p >= J1_GROWTH_EXEMPT_PCT)
    })
}

/// A year's loss leg: operating profit ≤ 0 or operating cash flow ≤ 0.
fn loss_year(a: &AnnualFacts) -> Option<bool> {
    kor(
        a.operating_profit.map(|v| v <= 0.0),
        a.operating_cash_flow.map(|v| v <= 0.0),
    )
}

/// J1 적자 비성장 over the newest annual statement and the year before it.
pub fn j1(latest: Option<&AnnualFacts>, prior: Option<&AnnualFacts>) -> Verdict {
    let Some(latest) = latest else {
        return Verdict::unjudged(Cause::NoStatement, None);
    };
    let as_of = Some(latest.available_date);
    let prior = prior.filter(|p| p.fiscal_year == latest.fiscal_year - 1);
    let both = kand(loss_year(latest), prior.and_then(loss_year));
    let no_growth = revenue_grew(latest, prior).map(|grew| !grew);
    match kand(both, no_growth) {
        Some(true) => Verdict::holds(Cause::LossTwoYearsNoGrowth, as_of),
        Some(false) if both == Some(false) => Verdict::passes(Cause::Profitable, as_of),
        Some(false) => Verdict::passes(Cause::GrowthExempt, as_of),
        None => {
            let cause = match prior {
                None => Cause::AnnualShort,
                Some(p) if p.currency != latest.currency && no_growth.is_none() => {
                    Cause::CurrencyChange
                }
                Some(_) => Cause::InputMissing,
            };
            Verdict::unjudged(cause, as_of)
        }
    }
}

/// J2 자본잠식 over the newest balance (and, US, the newest annual operating profit).
pub fn j2(market: MarketId, balance: Option<&Balance>, latest: Option<&AnnualFacts>) -> Verdict {
    let Some(balance) = balance else {
        return Verdict::unjudged(Cause::NoStatement, None);
    };
    let as_of = Some(balance.available_date);
    match market {
        MarketId::Kr => match (balance.total_equity, balance.capital_stock) {
            (Some(equity), Some(capital)) if capital > 0.0 => {
                if equity < capital {
                    Verdict::holds(Cause::EquityBelowCapital, as_of)
                } else {
                    Verdict::passes(Cause::EquityAtOrAboveCapital, as_of)
                }
            }
            _ => Verdict::unjudged(Cause::InputMissing, as_of),
        },
        MarketId::Us => {
            let Some(equity) = balance.total_equity else {
                return Verdict::unjudged(Cause::InputMissing, as_of);
            };
            if equity > 0.0 {
                return Verdict::passes(Cause::PositiveEquity, as_of);
            }
            let as_of = later(as_of, latest.map(|a| a.available_date));
            match latest.and_then(|a| a.operating_profit) {
                Some(op) if op > 0.0 => Verdict::passes(Cause::BuybackNegativeEquity, as_of),
                Some(_) => Verdict::holds(Cause::NegativeEquityOperatingLoss, as_of),
                None if latest.is_none() => Verdict::unjudged(Cause::NoStatement, as_of),
                None => Verdict::unjudged(Cause::InputMissing, as_of),
            }
        }
    }
}

// ── filing feeds ────────────────────────────────────────────────────────────

/// How far back a feed is complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// Complete from this day (`Date32`) through the session.
    Since(i32),
    /// Not usable for "none": nothing committed, or no coverage the source states.
    Unjudged(Cause),
}

/// The matching filings (or observed designation days) of one name from one source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feed {
    /// How far back the source is complete.
    pub coverage: Coverage,
    /// The days (`Date32`) of the matching filings, any order, each filing once.
    pub days: Vec<i32>,
}

/// A count rule over `[from, to]` (`Date32`, inclusive): holds with `hit` at `min` filings seen;
/// passes only when the feed covers the whole window ([`Coverage::Since`] ≤ `from`).
pub fn count_in_window(feed: &Feed, from: i32, to: i32, min: usize, hit: Cause) -> Verdict {
    let inside: Vec<i32> = feed
        .days
        .iter()
        .copied()
        .filter(|d| (from..=to).contains(d))
        .collect();
    if inside.len() >= min {
        return Verdict::holds(hit, inside.iter().copied().max());
    }
    match feed.coverage {
        Coverage::Since(since) if since <= from => Verdict::passes(Cause::UnderThreshold, Some(to)),
        Coverage::Since(_) => Verdict::unjudged(Cause::WindowShort, Some(to)),
        Coverage::Unjudged(cause) => Verdict::unjudged(cause, None),
    }
}

/// Two sources of one fact (J4: the exchange status and the designation filings): holds when
/// either sees it; passes when one covering the window sees none and the other does not see it;
/// else the first's cause.
pub fn either_source(a: Verdict, b: Verdict) -> Verdict {
    match (a.hit, b.hit) {
        (Some(true), _) => a,
        (_, Some(true)) => b,
        (Some(false), _) => a,
        (_, Some(false)) => b,
        _ => a,
    }
}

/// Two legs of one rule (J3: the filings or the share count): holds when either holds (its cause),
/// passes when both pass, else the first unjudged leg's cause.
pub fn either_leg(a: Verdict, b: Verdict) -> Verdict {
    match (a.hit, b.hit) {
        (Some(true), _) => a,
        (_, Some(true)) => b,
        (Some(false), Some(false)) => {
            Verdict::passes(Cause::UnderThreshold, later(a.as_of, b.as_of))
        }
        (None, _) => a,
        (_, None) => b,
    }
}

/// A share count over a window as read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shares {
    /// The count at the window's start and at its end: `(day, shares)`.
    Change {
        /// The latest observation on or before the window's first day.
        start: (i32, f64),
        /// The latest observation on or before the session.
        end: (i32, f64),
    },
    /// Not readable.
    Unjudged(Cause),
}

/// The share-count leg: holds at `bound` growth or more; unjudged when an action that changes the
/// count without a new holder's money ([`Cause::ShareActionInWindow`]) lands after the start
/// observation and by the end one (`action_days`, its first session on the new count).
pub fn shares_leg(shares: Shares, action_days: &[i32], bound: f64) -> Verdict {
    match shares {
        Shares::Unjudged(cause) => Verdict::unjudged(cause, None),
        Shares::Change { start, end } => {
            let as_of = Some(end.0);
            if action_days.iter().any(|d| *d > start.0 && *d <= end.0) {
                return Verdict::unjudged(Cause::ShareActionInWindow, as_of);
            }
            if !(start.1 > 0.0 && end.1.is_finite()) {
                return Verdict::unjudged(Cause::InputMissing, as_of);
            }
            if end.1 / start.1 - 1.0 >= bound {
                Verdict::holds(Cause::SharesGrowth, as_of)
            } else {
                Verdict::passes(Cause::UnderThreshold, as_of)
            }
        }
    }
}

/// J3 US (lead decision 2026-10-18): holds on `yoy` — the dei shares leg over 12 months
/// ([`shares_leg`] at [`J3_US_SHARES_YOY`]) — or on `count` — the offerings (S-1 · S-3 · F-1 · F-3
/// · 424B1 · 424B3 · 424B4 · 424B5) plus 8-K 3.02 over 24 months ([`count_in_window`] at
/// [`J3_MIN_FILINGS`]) — **and** `grown24` — the dei shares leg over the same 24 months at
/// [`J3_US_OFFERING_SHARES_GROWTH`]: a debt issuer's shelf takedowns alone never make it a
/// diluter. The second path with either part unjudged is unjudged with that part's cause — never
/// a pass or a hit on the count alone.
pub fn j3_us(yoy: Verdict, count: Verdict, grown24: Verdict) -> Verdict {
    let second = match (count.hit, grown24.hit) {
        (Some(true), Some(true)) => {
            Verdict::holds(Cause::DilutionFilings, later(count.as_of, grown24.as_of))
        }
        (Some(false), _) => count,
        (_, Some(false)) => Verdict::passes(Cause::UnderThreshold, grown24.as_of),
        (None, _) => count,
        (_, None) => grown24,
    };
    either_leg(yoy, second)
}

/// The junk cause of an `sec_filings` window that cannot be counted
/// ([`crate::sec_filings::WindowRead::cause`]).
pub fn sec_window_cause(cause: &str) -> Cause {
    match cause {
        crate::sec_filings::CAUSE_NOT_READ => Cause::SecFilerNotRead,
        crate::sec_filings::CAUSE_WINDOW_SHORT => Cause::SecListWindowShort,
        crate::sec_filings::CAUSE_READ_STALE => Cause::SecFilerReadStale,
        _ => Cause::SourceNotActive,
    }
}

// ── J7 · J8 ─────────────────────────────────────────────────────────────────

/// The 756-session drawdown as read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drawdown {
    /// `close / max(close of the window) − 1`.
    Known(f64),
    /// Not readable ([`Cause::D1HistoryShort`] · [`Cause::SeriesCut`] · [`Cause::NoBar`]).
    Unjudged(Cause),
}

/// J7 장기 열화: the drawdown at `session` and whether the operating profit improved.
pub fn j7(
    drawdown: Drawdown,
    session: i32,
    latest: Option<&AnnualFacts>,
    prior: Option<&AnnualFacts>,
) -> Verdict {
    let deep = match drawdown {
        Drawdown::Known(dd) if dd.is_finite() => Some(dd <= D3F_DD_BOUND),
        Drawdown::Known(_) => None,
        Drawdown::Unjudged(_) => None,
    };
    let prior = latest.and_then(|l| prior.filter(|p| p.fiscal_year == l.fiscal_year - 1));
    let not_improved = match (latest, prior) {
        (Some(l), Some(p)) if l.currency == p.currency => {
            match (l.operating_profit, p.operating_profit) {
                (Some(now), Some(before)) => Some(now <= before),
                _ => None,
            }
        }
        _ => None,
    };
    let as_of = Some(session);
    match kand(deep, not_improved) {
        Some(true) => Verdict::holds(Cause::LongDecayNoImprovement, as_of),
        Some(false) if deep == Some(false) => Verdict::passes(Cause::NoDeepDrawdown, as_of),
        Some(false) => Verdict::passes(Cause::ProfitImproving, as_of),
        None => {
            let cause = match (drawdown, latest, prior) {
                (Drawdown::Unjudged(cause), _, _) if deep.is_none() => cause,
                (Drawdown::Known(_), _, _) if deep.is_none() => Cause::InputMissing,
                (_, None, _) => Cause::NoStatement,
                (_, Some(_), None) => Cause::AnnualShort,
                (_, Some(l), Some(p)) if l.currency != p.currency => Cause::CurrencyChange,
                _ => Cause::InputMissing,
            };
            Verdict::unjudged(cause, as_of)
        }
    }
}

/// Whether `name` is a SPAC's by the name rule: KR contains `스팩`; US contains
/// `Acquisition Corp` (`Corporation` included), case aside.
pub fn spac_name(market: MarketId, name: &str) -> bool {
    match market {
        MarketId::Kr => name.contains("스팩"),
        MarketId::Us => name.to_ascii_lowercase().contains("acquisition corp"),
    }
}

/// The SIC code as read (US).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sic {
    /// The code the source states.
    Known(u32),
    /// Not readable.
    Unjudged(Cause),
}

/// J8 형태: the newest close `(day, close)` at or before the session, the name and (US) the SIC.
pub fn j8(market: MarketId, close: Option<(i32, f64)>, name: Option<&str>, sic: Sic) -> Verdict {
    let floor = match market {
        MarketId::Kr => J8_KR_MIN_PRICE,
        MarketId::Us => J8_US_MIN_PRICE,
    };
    let as_of = close.map(|(day, _)| day);
    let penny = close
        .filter(|(_, c)| c.is_finite() && *c > 0.0)
        .map(|(_, c)| c < floor);
    let by_name = name.map(|n| spac_name(market, n));
    let by_sic = match (market, sic) {
        (MarketId::Kr, _) => Some(false),
        (MarketId::Us, Sic::Known(code)) => Some(code == SPAC_SIC),
        (MarketId::Us, Sic::Unjudged(_)) => None,
    };
    match kor(penny, kor(by_name, by_sic)) {
        Some(true) => {
            let cause = if penny == Some(true) {
                Cause::Penny
            } else if by_name == Some(true) {
                Cause::SpacName
            } else {
                Cause::SpacSic
            };
            Verdict::holds(cause, as_of)
        }
        Some(false) => Verdict::passes(Cause::PriceAndFormOk, as_of),
        None => {
            let cause = if penny.is_none() {
                Cause::NoBar
            } else if by_name.is_none() {
                Cause::NameMissing
            } else if let Sic::Unjudged(cause) = sic {
                cause
            } else {
                Cause::InputMissing
            };
            Verdict::unjudged(cause, as_of)
        }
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

    fn annual(year: i32, revenue: f64, op: f64, ocf: f64) -> AnnualFacts {
        AnnualFacts {
            fiscal_year: year,
            available_date: day(&format!("{}-03-15", year + 1)),
            currency: "KRW".to_string(),
            revenue: Some(revenue),
            operating_profit: Some(op),
            operating_cash_flow: Some(ocf),
            revenue_yoy_pct: None,
            eps: None,
        }
    }

    fn period(year: i32, available: &str, numbers: &[(&str, f64)]) -> PeriodRow {
        let mut values = vec![None; PERIOD_NUMBER_COLUMNS.len()];
        for (name, value) in numbers {
            let at = PERIOD_NUMBER_COLUMNS
                .iter()
                .position(|c| c == name)
                .expect("a period column");
            values[at] = Some(*value);
        }
        PeriodRow {
            instrument_id: "000020".into(),
            market: "KR".into(),
            period: format!("{year}FY"),
            period_type: "ANNUAL".into(),
            fiscal_year: year,
            fiscal_quarter: None,
            statement_scope: "CONSOLIDATED".into(),
            currency: "KRW".into(),
            unit: 1,
            income_basis: Some("ANNUAL".into()),
            cash_flow_basis: Some("ANNUAL".into()),
            flow_receipt: None,
            cash_flow_derivation: None,
            coverage: 1.0,
            proxy_fields: Vec::new(),
            numbers: values,
            source_id: "opendart_multi_account".into(),
            source_revision: format!("dartmulti:{year}0001:11011:CONSOLIDATED"),
            available_date: Some(day(available)),
            ingested_at_ns: 0,
            quality: "HEALTHY".into(),
            revision: 0,
        }
    }

    /// The cause table and the enum agree: every cause one code, codes unique, the ranges kept.
    #[test]
    fn the_cause_table_matches_the_enum() {
        let mut codes: Vec<i64> = JUNK_CAUSES.iter().map(|(c, _)| *c).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), JUNK_CAUSES.len());
        for cause in Cause::ALL {
            assert_eq!(Cause::from_code(cause.code()), Some(cause));
        }
        assert_eq!(Cause::WindowShort.name(), "WINDOW_SHORT");
        assert_eq!(Cause::LossTwoYearsNoGrowth.code(), 1);
        assert_eq!(Cause::Profitable.code(), 20);
        assert_eq!(Cause::SourceNotActive.code(), 52);
        assert_eq!(Cause::SicNotStated.code(), 58);
        assert_eq!(JUNK_FIELDS.len(), 2 + 3 * RULES.len());
        for (n, (field, _)) in RULES.iter().enumerate() {
            assert_eq!(*field, format!("j{}", n + 1));
            for suffix in ["", "_cause", "_as_of"] {
                assert!(JUNK_FIELDS.contains(&format!("{field}{suffix}").as_str()));
            }
        }
    }

    /// Every rule has an input whose known legs cannot decide it: it is unjudged (never 0 or 1) and
    /// names why — and the record code carries the rule and the cause.
    #[test]
    fn junk_unknown_never_excludes_and_names_the_cause() {
        // J1: a loss year, no year before it.
        let loss = annual(2025, 100.0, -5.0, 3.0);
        let v = j1(Some(&loss), None);
        assert_eq!((v.hit, v.cause), (None, Cause::AnnualShort));
        assert_eq!(unjudged_code(1, v.cause), "JUNK_J1_UNJUDGED:ANNUAL_SHORT");
        // J1: operating profit positive, cash flow unknown — the year is not "profitable".
        let mut half = annual(2025, 100.0, 5.0, 0.0);
        half.operating_cash_flow = None;
        let prior = annual(2024, 99.0, -1.0, -1.0);
        let v = j1(Some(&half), Some(&prior));
        assert_eq!((v.hit, v.cause), (None, Cause::InputMissing));
        // J2 KR: capital stock unknown.
        let balance = Balance {
            fiscal_year: 2026,
            quarter: 2,
            available_date: day("2026-08-14"),
            total_equity: Some(50.0),
            capital_stock: None,
        };
        let v = j2(MarketId::Kr, Some(&balance), None);
        assert_eq!((v.hit, v.cause), (None, Cause::InputMissing));
        // J2 US: negative equity, no annual statement.
        let negative = Balance {
            total_equity: Some(-1.0),
            ..balance.clone()
        };
        let v = j2(MarketId::Us, Some(&negative), None);
        assert_eq!((v.hit, v.cause), (None, Cause::NoStatement));
        // J3: two decisions on a feed that starts inside the window, shares not readable.
        let (from, to) = (day("2024-10-18"), day("2026-10-18"));
        let feed = Feed {
            coverage: Coverage::Since(day("2026-07-01")),
            days: vec![day("2026-08-01"), day("2026-09-01")],
        };
        let count = count_in_window(&feed, from, to, J3_MIN_FILINGS, Cause::DilutionFilings);
        let shares = shares_leg(
            Shares::Unjudged(Cause::SharesWindowShort),
            &[],
            J3_KR_SHARES_GROWTH,
        );
        let v = either_leg(count, shares);
        assert_eq!((v.hit, v.cause), (None, Cause::WindowShort));
        assert_eq!(unjudged_code(3, v.cause), "JUNK_J3_UNJUDGED:WINDOW_SHORT");
        // J4 · J5 · J6: no source committed.
        let none = Feed {
            coverage: Coverage::Unjudged(Cause::SourceNotActive),
            days: Vec::new(),
        };
        let v = count_in_window(&none, from, to, 1, Cause::AuditFiling);
        assert_eq!((v.hit, v.cause), (None, Cause::SourceNotActive));
        let v = either_source(
            count_in_window(&none, from, to, 1, Cause::DesignationObserved),
            count_in_window(&none, from, to, 1, Cause::DesignationFiling),
        );
        assert_eq!((v.hit, v.cause), (None, Cause::SourceNotActive));
        // J7: deep drawdown, the year before unknown.
        let decayed = annual(2025, 100.0, 1.0, 1.0);
        let v = j7(Drawdown::Known(-0.7), to, Some(&decayed), None);
        assert_eq!((v.hit, v.cause), (None, Cause::AnnualShort));
        // J7: an improving company whose drawdown is unknown still passes (a known leg decides).
        let before = annual(2024, 100.0, -3.0, 1.0);
        let v = j7(
            Drawdown::Unjudged(Cause::D1HistoryShort),
            to,
            Some(&decayed),
            Some(&before),
        );
        assert_eq!((v.hit, v.cause), (Some(false), Cause::ProfitImproving));
        // ... and a decaying one with the drawdown unknown is unjudged for the drawdown's cause.
        let worse = annual(2024, 100.0, 9.0, 1.0);
        let v = j7(
            Drawdown::Unjudged(Cause::D1HistoryShort),
            to,
            Some(&decayed),
            Some(&worse),
        );
        assert_eq!((v.hit, v.cause), (None, Cause::D1HistoryShort));
        // J8 US: price over the floor, a common name, no SIC source.
        let v = j8(
            MarketId::Us,
            Some((to, 12.0)),
            Some("Agilent Technologies, Inc. Common Stock"),
            Sic::Unjudged(Cause::SourceNotActive),
        );
        assert_eq!((v.hit, v.cause), (None, Cause::SourceNotActive));
        // J8 KR: no name.
        let v = j8(
            MarketId::Kr,
            Some((to, 5_000.0)),
            None,
            Sic::Unjudged(Cause::SourceNotActive),
        );
        assert_eq!((v.hit, v.cause), (None, Cause::NameMissing));
    }

    /// A small company with two loss years whose revenue grows fast passes J1 (the exemption).
    #[test]
    fn small_growth_company_passes_j1() {
        let latest = annual(2025, 145.0, -20.0, -10.0);
        let prior = annual(2024, 100.0, -30.0, -15.0);
        let v = j1(Some(&latest), Some(&prior));
        assert_eq!((v.hit, v.cause), (Some(false), Cause::GrowthExempt));
        assert_eq!(v.as_of, Some(latest.available_date));
        // The same losses without the growth: junk.
        let flat = annual(2025, 105.0, -20.0, -10.0);
        let v = j1(Some(&flat), Some(&prior));
        assert_eq!((v.hit, v.cause), (Some(true), Cause::LossTwoYearsNoGrowth));
        // A profitable year passes whatever the other says.
        let fine = annual(2025, 90.0, 10.0, 5.0);
        let v = j1(Some(&fine), None);
        assert_eq!((v.hit, v.cause), (Some(false), Cause::Profitable));
        // No year before, but the statement's own YoY column states the growth.
        let mut stated = annual(2025, 100.0, -1.0, -1.0);
        stated.revenue_yoy_pct = Some(35.0);
        let v = j1(Some(&stated), None);
        assert_eq!((v.hit, v.cause), (Some(false), Cause::GrowthExempt));
    }

    /// A large company 60 % under its three-year high whose operating profit fell: J7 holds; the
    /// same drawdown with a rising profit passes.
    #[test]
    fn large_decaying_company_fails_j7() {
        let session = day("2026-10-16");
        let latest = annual(2025, 9e12, 4e11, 6e11);
        let prior = annual(2024, 1e13, 9e11, 1e12);
        let v = j7(Drawdown::Known(-0.60), session, Some(&latest), Some(&prior));
        assert_eq!(
            (v.hit, v.cause, v.as_of),
            (Some(true), Cause::LongDecayNoImprovement, Some(session))
        );
        let recovering = annual(2025, 9e12, 1.2e12, 6e11);
        let v = j7(
            Drawdown::Known(-0.60),
            session,
            Some(&recovering),
            Some(&prior),
        );
        assert_eq!((v.hit, v.cause), (Some(false), Cause::ProfitImproving));
        let shallow = j7(Drawdown::Known(-0.40), session, Some(&latest), Some(&prior));
        assert_eq!(
            (shallow.hit, shallow.cause),
            (Some(false), Cause::NoDeepDrawdown)
        );
        // The bound itself holds (`≤`).
        let edge = j7(
            Drawdown::Known(D3F_DD_BOUND),
            session,
            Some(&latest),
            Some(&prior),
        );
        assert_eq!(edge.hit, Some(true));
    }

    /// A US company with negative equity from buybacks and an operating profit passes J2; with an
    /// operating loss it holds; positive equity passes.
    #[test]
    fn us_buyback_negative_equity_passes_j2() {
        let balance = Balance {
            fiscal_year: 2026,
            quarter: 2,
            available_date: day("2026-08-01"),
            total_equity: Some(-5e9),
            capital_stock: Some(1e6),
        };
        let mut latest = annual(2025, 3e10, 1e10, 9e9);
        latest.currency = "USD".into();
        let v = j2(MarketId::Us, Some(&balance), Some(&latest));
        assert_eq!(
            (v.hit, v.cause),
            (Some(false), Cause::BuybackNegativeEquity)
        );
        assert_eq!(v.as_of, Some(day("2026-08-01")));
        latest.operating_profit = Some(-2e8);
        let v = j2(MarketId::Us, Some(&balance), Some(&latest));
        assert_eq!(
            (v.hit, v.cause),
            (Some(true), Cause::NegativeEquityOperatingLoss)
        );
        let positive = Balance {
            total_equity: Some(1.0),
            ..balance
        };
        let v = j2(MarketId::Us, Some(&positive), Some(&latest));
        assert_eq!((v.hit, v.cause), (Some(false), Cause::PositiveEquity));
    }

    /// KR: equity under the capital stock is a partial impairment — J2 holds before KRX's 50 %.
    #[test]
    fn kr_partial_capital_impairment_fails_j2() {
        let impaired = Balance {
            fiscal_year: 2026,
            quarter: 2,
            available_date: day("2026-08-14"),
            total_equity: Some(80e8),
            capital_stock: Some(100e8),
        };
        let v = j2(MarketId::Kr, Some(&impaired), None);
        assert_eq!(
            (v.hit, v.cause, v.as_of),
            (
                Some(true),
                Cause::EquityBelowCapital,
                Some(day("2026-08-14"))
            )
        );
        let whole = Balance {
            total_equity: Some(100e8),
            ..impaired
        };
        let v = j2(MarketId::Kr, Some(&whole), None);
        assert_eq!(
            (v.hit, v.cause),
            (Some(false), Cause::EquityAtOrAboveCapital)
        );
    }

    /// Three dilutive decisions in 24 months hold J3 even on a feed that starts inside the window;
    /// two pass only over a covering feed; the share leg holds alone at +30 % and is unjudged when
    /// a split lands inside its window.
    #[test]
    fn dilution_three_in_24_months_fails_j3() {
        let to = day("2026-10-18");
        let from = months_before(to, J3_WINDOW_MONTHS).expect("a day");
        assert_eq!(from, day("2024-10-18"));
        let three = Feed {
            coverage: Coverage::Since(day("2026-07-01")),
            days: vec![day("2026-07-10"), day("2026-08-20"), day("2026-10-01")],
        };
        let v = count_in_window(&three, from, to, J3_MIN_FILINGS, Cause::DilutionFilings);
        assert_eq!(
            (v.hit, v.cause, v.as_of),
            (Some(true), Cause::DilutionFilings, Some(day("2026-10-01")))
        );
        let shares = shares_leg(
            Shares::Unjudged(Cause::SharesWindowShort),
            &[],
            J3_KR_SHARES_GROWTH,
        );
        assert_eq!(either_leg(v, shares).hit, Some(true));
        // A decision before the window does not count.
        let old = Feed {
            coverage: Coverage::Since(day("2015-01-02")),
            days: vec![day("2024-10-17"), day("2025-01-10"), day("2026-01-10")],
        };
        let v = count_in_window(&old, from, to, J3_MIN_FILINGS, Cause::DilutionFilings);
        assert_eq!((v.hit, v.cause), (Some(false), Cause::UnderThreshold));
        // Shares +35 % over the window: holds alone.
        let grown = Shares::Change {
            start: (day("2024-10-17"), 10_000_000.0),
            end: (day("2026-10-16"), 13_500_000.0),
        };
        let leg = shares_leg(grown, &[], J3_KR_SHARES_GROWTH);
        assert_eq!((leg.hit, leg.cause), (Some(true), Cause::SharesGrowth));
        assert_eq!(either_leg(v, leg).cause, Cause::SharesGrowth);
        // A 5:1 split inside the window: the raw count says nothing.
        let split = shares_leg(grown, &[day("2025-06-02")], J3_KR_SHARES_GROWTH);
        assert_eq!((split.hit, split.cause), (None, Cause::ShareActionInWindow));
        // +10 %: the leg passes; with the filings passing too, J3 passes.
        let modest = Shares::Change {
            start: (day("2024-10-17"), 10_000_000.0),
            end: (day("2026-10-16"), 11_000_000.0),
        };
        let both = either_leg(v, shares_leg(modest, &[], J3_KR_SHARES_GROWTH));
        assert_eq!((both.hit, both.cause), (Some(false), Cause::UnderThreshold));
    }

    /// J3 US (lead decision 10-18): shares +20 % in a year hold alone; three offerings hold only
    /// beside +10 % shares over the 24 months (a debt issuer's takedowns pass); with the shares
    /// unknown the count decides nothing.
    #[test]
    fn us_offerings_need_share_growth_for_j3() {
        let s = day("2026-10-16");
        let from = months_before(s, J3_WINDOW_MONTHS).expect("a day");
        let filings = Feed {
            coverage: Coverage::Since(from),
            days: vec![day("2025-03-03"), day("2025-11-03"), day("2026-06-01")],
        };
        let count = count_in_window(&filings, from, s, J3_MIN_FILINGS, Cause::DilutionFilings);
        assert_eq!(count.hit, Some(true));
        let change = |start: f64, end: f64| Shares::Change {
            start: (day("2024-10-15"), start),
            end: (day("2026-10-01"), end),
        };
        let flat_year = shares_leg(change(100.0, 101.0), &[], J3_US_SHARES_YOY);
        let debt = j3_us(
            flat_year,
            count,
            shares_leg(change(100.0, 102.0), &[], J3_US_OFFERING_SHARES_GROWTH),
        );
        assert_eq!((debt.hit, debt.cause), (Some(false), Cause::UnderThreshold));
        let diluter = j3_us(
            flat_year,
            count,
            shares_leg(change(100.0, 112.0), &[], J3_US_OFFERING_SHARES_GROWTH),
        );
        assert_eq!(
            (diluter.hit, diluter.cause),
            (Some(true), Cause::DilutionFilings)
        );
        let unknown = Shares::Unjudged(Cause::DeiHistoryShort);
        let blind = j3_us(
            shares_leg(unknown, &[], J3_US_SHARES_YOY),
            count,
            shares_leg(unknown, &[], J3_US_OFFERING_SHARES_GROWTH),
        );
        assert_eq!((blind.hit, blind.cause), (None, Cause::DeiHistoryShort));
        let year = shares_leg(change(100.0, 125.0), &[], J3_US_SHARES_YOY);
        let grown = j3_us(
            year,
            Verdict::unjudged(Cause::SecFilerNotRead, None),
            shares_leg(unknown, &[], J3_US_OFFERING_SHARES_GROWTH),
        );
        assert_eq!((grown.hit, grown.cause), (Some(true), Cause::SharesGrowth));
        assert_eq!(
            sec_window_cause(crate::sec_filings::CAUSE_WINDOW_SHORT),
            Cause::SecListWindowShort
        );
    }

    /// J8: a KR SPAC by name, a US stock under $1, a US blank check by name — all hold; a KR
    /// common share over ₩1,000 passes.
    #[test]
    fn spac_and_penny_fail_j8() {
        let s = day("2026-10-16");
        let none = Sic::Unjudged(Cause::SourceNotActive);
        let v = j8(
            MarketId::Kr,
            Some((s, 2_050.0)),
            Some("하나금융27호스팩"),
            none,
        );
        assert_eq!((v.hit, v.cause), (Some(true), Cause::SpacName));
        let v = j8(
            MarketId::Us,
            Some((s, 0.81)),
            Some("Tiny Corp Common Stock"),
            none,
        );
        assert_eq!(
            (v.hit, v.cause, v.as_of),
            (Some(true), Cause::Penny, Some(s))
        );
        let v = j8(
            MarketId::Us,
            Some((s, 10.02)),
            Some("Blue Ocean Acquisition Corp Class A Ordinary Shares"),
            none,
        );
        assert_eq!((v.hit, v.cause), (Some(true), Cause::SpacName));
        let v = j8(
            MarketId::Us,
            Some((s, 10.02)),
            Some("Plain Co"),
            Sic::Known(SPAC_SIC),
        );
        assert_eq!((v.hit, v.cause), (Some(true), Cause::SpacSic));
        let v = j8(
            MarketId::Us,
            Some((s, 30.0)),
            Some("Plain Co"),
            Sic::Known(3_841),
        );
        assert_eq!((v.hit, v.cause), (Some(false), Cause::PriceAndFormOk));
        let v = j8(MarketId::Kr, Some((s, 999.0)), Some("삼성전자"), none);
        assert_eq!((v.hit, v.cause), (Some(true), Cause::Penny));
        let v = j8(MarketId::Kr, Some((s, 1_000.0)), Some("삼성전자"), none);
        assert_eq!((v.hit, v.cause), (Some(false), Cause::PriceAndFormOk));
    }

    /// The statements the rules read are the ones filed by the session: a later receipt (a newer
    /// year, a restatement) is not read before its day, whatever the cutoff.
    #[test]
    fn junk_inputs_are_pit_by_available_date() {
        let fy24 = period(
            2024,
            "2025-03-18",
            &[
                ("revenue", 100.0),
                ("operating_profit", -5.0),
                ("operating_cash_flow", -1.0),
            ],
        );
        let fy25 = period(
            2025,
            "2026-03-17",
            &[
                ("revenue", 101.0),
                ("operating_profit", -7.0),
                ("operating_cash_flow", -2.0),
            ],
        );
        let rows = vec![&fy24, &fy25];
        // Before the 2025 report: the newest year known is 2024, the year before it unknown.
        let (latest, prior) = annual_pair(&rows, day("2026-03-16"), i64::MAX);
        assert_eq!(latest.as_ref().map(|a| a.fiscal_year), Some(2024));
        assert!(prior.is_none());
        assert_eq!(
            j1(latest.as_ref(), prior.as_ref()).cause,
            Cause::AnnualShort
        );
        // On its receipt day it is read.
        let (latest, prior) = annual_pair(&rows, day("2026-03-17"), i64::MAX);
        assert_eq!(latest.as_ref().map(|a| a.fiscal_year), Some(2025));
        let v = j1(latest.as_ref(), prior.as_ref());
        assert_eq!((v.hit, v.as_of), (Some(true), Some(day("2026-03-17"))));
        // The balance is the newest period filed by the session.
        let mut q2 = period(
            2026,
            "2026-08-14",
            &[("total_equity", 40.0), ("capital_stock", 50.0)],
        );
        q2.period = "2026 반기".into();
        q2.period_type = "QUARTERLY".into();
        q2.fiscal_quarter = Some(2);
        let mut fy25b = fy25.clone();
        fy25b.numbers = period(
            2025,
            "2026-03-17",
            &[("total_equity", 60.0), ("capital_stock", 50.0)],
        )
        .numbers;
        let rows = vec![&fy25b, &q2];
        let before = latest_balance(&rows, day("2026-08-13"), i64::MAX).expect("a balance");
        assert_eq!((before.fiscal_year, before.quarter), (2025, 4));
        assert_eq!(j2(MarketId::Kr, Some(&before), None).hit, Some(false));
        let after = latest_balance(&rows, day("2026-08-14"), i64::MAX).expect("a balance");
        assert_eq!((after.fiscal_year, after.quarter), (2026, 2));
        assert_eq!(j2(MarketId::Kr, Some(&after), None).hit, Some(true));
        // A row ingested after the run's cutoff is not read either.
        assert!(annual_facts(&[&fy25], day("2026-10-01"), -1, None).is_none());
    }
}
