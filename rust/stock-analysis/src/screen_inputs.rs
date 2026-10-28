//! The screener input tags the runner reads but nothing produced (audit 2026-10-04
//! "검색식 입력 태그 7종 생산자 없음"), as observe-only instrument-scope features
//! (`lake/features/features/market=<M>/scope=INSTRUMENT/set=<set>`, `plan/DAT.md`
//! DAT-24). The rules are the legacy producers' ([`stock_data::screen::inputs`]); this
//! module only chooses what was knowable and writes the answer.
//!
//! | set | feature (`<set>__<name>`) | kind | from |
//! |---|---|---|---|
//! | `scrin_fund` | `fund_quality_strong` (1/0) · `piotroski_f_score` · `piotroski_coverage` | QTY | analysis lake `fundamental_periods` (KR DART · US SEC), [`crate::piotroski`] |
//! | `scrin_fund` | `sue_premium` (1/0) · `sue_value` (STAT) · `eps_points` | QTY/STAT | same periods' annual EPS, consecutive fiscal years, newest five |
//! | `scrin_flow` (KR) | `supply_streak` (1/0) · `supply_accel` (1/0) · `combined_streak` · `flows_age_days` | QTY | `state/acc_inputs/KR/*.acc_inputs.v1.json` `flows` (KIS `FHPTJ04160001`, net **quantity**) |
//! | `scrin_short` (KR) | `short_cover` (1/0) · `short_surge` (1/0) · `short_rel_change` (STAT) | QTY/STAT | `state/krx_supply_short/short_balance/KR_short_balance_<D>.json` (KRX MDC 순보유잔고 CSV inbox, ratio %) |
//! | `scrin_short` (KR) | `short_surge_proxy` (1/0) · `short_surge_proxy_pred` (STAT) | QTY/STAT | features `kr_loan` + `kr_ssts` (KIS daily lending `HHPST074500C0` + short sales `FHPST04830000`, `plan/DAT.md` DAT-27) |
//! | `scrin_short` (US) | `short_cover_finra` (1/0) · `short_rel_change_finra` (STAT) — **DEGRADED** | QTY/STAT | features `us_shint` (FINRA semi-monthly short interest, shares) |
//! | `scrin_select` (KR) | `rule_a_trend_cash` · `rule_b_high_value` (1/0) · `eligible` (1/0) · `ineligible_bits` · `session` (YYYYMMDD) · `fund_fiscal_year` · `fund_scope` (1 consolidated · 2 separate) | QTY | canonical lake KR `D1` on its view + analysis lake `fundamental_periods`, [`crate::selection`] (`STRATEGY.md` §3-2a, STR-30) |
//! | `scrin_select` (KR) | `rule_a_reason` · `rule_b_reason` — only when the rule is `MISSING`: [`SELECT_MISSING_REASONS`] (1 `outside_population` · 2 `no_annual_statement` · 3 `financial_input_missing` · 4 `no_score`) | QTY | same |
//! | `scrin_select` (KR) | `near_high` · `trend_tpl` · `adv20_research` · `cash_quality` · `earn_yield` · `pctile_a` · `pctile_b` | STAT | same |
//! | `scrin_select` (KR) | `dd756` (STAT) · `op_profit_pos` (1/0) · `d3f_hit` (1/0) — the D3 filter, observation only (SB-16, `docs/research/2026-10-12-d3-filter-forward/PREREGISTRATION.md`) | STAT/QTY | canonical lake KR `D1` view over [`D3F_LOOKBACK_DAYS`] (a read of its own) + the same annual statement |
//! | `scrin_junk` (KR · US) | `session` · `rule` · `j1`…`j8` (1/0, `MISSING` = unjudged) · `j<n>_cause` · `j<n>_as_of` — the junk hard filter's eight rules ([`crate::junk`], FLOW-1018 §1-1, rule [`crate::junk::JUNK_RULE`]) | QTY | D1 view ([`crate::screen_sources::read_daily`]) · `fundamental_periods` · KR: DS005 events · `dart_filings.v1` · `kr_status` · `instrument_reference` · US: `sec_filings.v1` + `sec_filers.v1` · `sec_facts.v1` dei · the 8-K events' 3.01 readings · both `corporate_actions` |
//! | `scrin_honey` (KR · US) | the company grade — 꿀종목 ([`crate::honey`], rule `honey.2026-10-26.1`): score, grade, listed (S), the listed run's `since` (carried from the set's previous run), each company item's f or cause, the price states and the three S2 tags | QTY/STAT | written by the `story` family from the instrument's own `scrin_story` rows, the D1 lane's price states and the set's previous run |
//! | `scrin_story` (KR · US) | `session` · `rule` · the nine story items' measured inputs and their `<component>_cause` ([`crate::story_inputs`], FLOW-1018 §1-3, rule [`crate::story_inputs::STORY_RULE`]) | QTY/STAT | the same + `company_news.v1` · `consensus.v1` · `investor_flows.v1` · `ownership.v1` (US Form 4) · theme baskets ([`crate::theme_baskets`]) |
//!
//! The `junk` and `story` families' report: `decided` counts a `scrin_junk` rule as
//! (holds, passes) and a `scrin_story` component as (names fully known, 0); `unknown` counts a junk
//! rule by its record code (`JUNK_J3_UNJUDGED:WINDOW_SHORT`) and a story component by its cause —
//! the per-market unjudged share FLOW-1018 §1-1 reports daily.
//!
//! A tag value is `1` (the screen's `Present`) or `0` (`Absent`, decided on enough
//! data); a row with quality `MISSING` and no value is `Unknown` — the producer looked
//! and could not decide (the reason is counted in the run report, not in the row —
//! except `scrin_select`, whose rule reasons are rows of their own for the desk).
//! No row at all = the producer had no input for the instrument (also `Unknown`).
//!
//! # Clocks
//!
//! `ts_ns` = the run's knowledge cutoff (the run instant for today's market date, the
//! last nanosecond of `--as-of` for a research run), `available_at_ns` = the run
//! instant. Inputs are read as of the cutoff on both clocks the sources state:
//! periods filed by the as-of date **and** ingested by the cutoff; the newest
//! `acc_inputs` document produced by the cutoff; balance files published by the as-of
//! date and imported by the cutoff; `us_shint`, `kr_loan` and `kr_ssts` rows available
//! by the cutoff and describing a day on or before the as-of date.
//!
//! # Definitions kept, and the two that differ
//!
//! * Supply streaks read net **quantities** (the `acc_inputs` source); the legacy
//!   provider read net **amounts**. The streak is sign-only (identical); the
//!   acceleration compares the latest day with the streak's mean in the same unit
//!   (the legacy calls the unit harmless — a price move inside the streak can tip it).
//! * `short_cover` / `short_surge` (KR) need the latest balance and the one five KRX
//!   balance days before it (six days; the calendar = every day any instrument has a
//!   balance in the files read): fewer, or an instrument whose balances start inside
//!   the window, is `SHORT_BALANCE_HISTORY_SHORT`; a hole on one of its six days is
//!   `KRX_BALANCE_GAP` — never a
//!   change over a shorter span (대표님 2026-10-10; the legacy compared against the
//!   oldest of as few as two observations).
//! * `short_cover_finra` runs the KRX rule over FINRA's semi-monthly reports: five
//!   **reports** back (≈ ten weeks, not five sessions), shares (not a ratio of listed
//!   shares), and a 35-day staleness limit (a report is published ≈ a week after its
//!   settlement date). "Five reports back" counts FINRA's settlement days (every day
//!   any instrument reported), so the change needs six of them: fewer in the lake, or
//!   an instrument without a position on one of its six, is `MISSING`
//!   (`SHORT_BALANCE_HISTORY_SHORT` · `FINRA_SETTLEMENT_GAP`), never a change over a
//!   shorter span. A window with a reported split is `MISSING`. It is a separate
//!   feature with quality `DEGRADED` so no reader takes it for the KR tag's meaning;
//!   using it as `SHORT_COVER_CANDIDATE` for the US is an owner decision.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use arrow::array::RecordBatch;
use serde::Deserialize;
use stock_data::screen::inputs::{
    self as kernel, BalanceDay, FlowDay, SueParams, TagState, TagVerdict,
};
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{FEATURES_DATASET, instrument_features_segment};
use stock_domain::market::MarketId;

use crate::compute::{piotroski_inputs, read_periods, select_periods_for, select_periods_limited};
use crate::error::{Result, invalid};
use crate::feature_commit::{OwnedFeature, PartitionWrite, commit_features, month_of};
use crate::ingest::read_committed;
use crate::piotroski;
use crate::staging::PeriodRow;
use crate::time::{date_label, date32, day_start_ns, market_tz, session_date};

/// Rule version of this producer (sources, clocks, row layout).
/// `2026-10-12.1`: `scrin_select` adds the D3 filter fields (`dd756` · `op_profit_pos` · `d3f_hit`, SB-16).
/// `2026-10-18.1`: the `junk` (`scrin_junk`, T4.10) and `story` (`scrin_story`, T4.5) families, KR
/// and US; the other sets' rows are unchanged.
/// `2026-10-18.2`: the news tone — `scrin_news` adds `good` · `bad` · `neutral` · `tone_rule` per
/// day, `scrin_story` the `ns_*` tone fields ([`crate::news_tone`], story rule `.2`).
/// `2026-10-18.3`: `scrin_story` drops `ns_count_3d` · `ns_count_60d` · `ns_ratio` (story rule
/// `.3`: the news item is the tone); `scrin_news` unchanged.
/// `2026-10-19.1`: `scrin_news` retired (G2-T4, Naver terms K1 2.3: no count or tone of a KR item is
/// stored past its 21 days — each run counts the held items); `scrin_story` drops the 60-day tone
/// fields (story rule `2026-10-19.1`).
pub const SCREEN_INPUTS_RULE: &str = "screen-inputs.2026-10-19.1";
/// Writer identity.
pub const WRITER_ID: &str = "stock_analysis.screen_inputs";
/// Fundamentals set.
pub const SET_FUND: &str = "scrin_fund";
/// Investor-flow set (KR).
pub const SET_FLOW: &str = "scrin_flow";
/// Short-balance set.
pub const SET_SHORT: &str = "scrin_short";
/// Most annual EPS points the SUE reads ("동일분기 5개년 EPS", `sue_pead.py`).
pub const SUE_MAX_POINTS: usize = 5;
/// Newest balance publications read (≥ lookback + 1 with holiday room).
pub const SHORT_FILES: usize = 20;
/// `short_cover_finra` staleness limit, calendar days (module doc).
pub const FINRA_MAX_STALE_DAYS: i32 = 35;
/// Months of `us_shint` read back from the cutoff (five semi-monthly reports + room).
pub const FINRA_MONTHS: i32 = 6;
/// `short_cover_finra` unknown reason: the instrument has no position on one of the
/// six settlement days its window spans.
pub const FINRA_SETTLEMENT_GAP: &str = "FINRA_SETTLEMENT_GAP";
/// `short_cover` / `short_surge` (KR) unknown reason: the instrument has no balance
/// on one of the six KRX balance days its window spans.
pub const KRX_BALANCE_GAP: &str = "KRX_BALANCE_GAP";
/// KIS lending rows (DAT-27 proxy input).
pub const SET_KR_LOAN: &str = "kr_loan";
/// KIS short-sale rows (DAT-27 proxy input).
pub const SET_KR_SSTS: &str = "kr_ssts";
/// Calendar days of `kr_loan`/`kr_ssts` read back from the as-of date (six KIS
/// business days needed, holidays and a missed run of room).
pub const PROXY_LOOKBACK_DAYS: i32 = 40;

/// The run's clocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// Market-local date the tags are for.
    pub as_of: i32,
    /// Knowledge cutoff (UTC ns) — the rows' `ts_ns`.
    pub cutoff_ns: i64,
    /// The run instant — the rows' `available_at_ns`.
    pub now_ns: i64,
}

impl Clock {
    /// Today's market date at `now_ns`, or the end of `as_of` (which must have ended).
    ///
    /// # Errors
    ///
    /// An as-of date not yet over in the market, or an unknown market.
    pub fn new(market: &str, as_of: Option<i32>, now_ns: i64) -> Result<Clock> {
        let tz = market_tz(market)?;
        let today = session_date(tz, now_ns)
            .map(date32)
            .ok_or_else(|| invalid("now is not an instant"))?;
        match as_of {
            None => Ok(Clock {
                as_of: today,
                cutoff_ns: now_ns,
                now_ns,
            }),
            Some(day) if day == today => Ok(Clock {
                as_of: day,
                cutoff_ns: now_ns,
                now_ns,
            }),
            Some(day) if day < today => {
                let end =
                    day_start_ns(tz, day + 1).ok_or_else(|| invalid("as-of out of range"))? - 1;
                Ok(Clock {
                    as_of: day,
                    cutoff_ns: end,
                    now_ns,
                })
            }
            Some(day) => Err(invalid(format!(
                "--as-of {} is after the market date {} — a tag cannot describe a day not yet known",
                date_label(day),
                date_label(today)
            ))),
        }
    }
}

/// Per feature: decided present / absent / unknown by reason; plus inputs skipped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// `feature → (present, absent)`.
    pub decided: BTreeMap<String, (usize, usize)>,
    /// `feature → reason → count`.
    pub unknown: BTreeMap<String, BTreeMap<String, usize>>,
    /// Source tickers the symbol master did not resolve at the cutoff.
    pub unresolved: BTreeSet<String>,
    /// What an input said about itself (file chosen, nothing found, …).
    pub notes: Vec<String>,
    /// The partition writes.
    pub writes: Vec<PartitionWrite>,
}

impl Report {
    fn count(&mut self, feature: &str, verdict: TagVerdict) {
        match verdict.state {
            TagState::Present => self.decided.entry(feature.into()).or_default().0 += 1,
            TagState::Absent => self.decided.entry(feature.into()).or_default().1 += 1,
            TagState::Unknown => {
                *self
                    .unknown
                    .entry(feature.into())
                    .or_default()
                    .entry(verdict.reason.unwrap_or("UNKNOWN").into())
                    .or_default() += 1;
            }
        }
    }
}

/// Rows of one instrument for one set.
struct Emit<'a> {
    id: &'a str,
    set: &'static str,
    clock: Clock,
    quality: &'static str,
    rows: &'a mut Vec<OwnedFeature>,
}

impl Emit<'_> {
    fn fid(&self, name: &str) -> String {
        format!("{}__{name}", self.set)
    }

    fn tag(&mut self, report: &mut Report, name: &str, verdict: TagVerdict) {
        report.count(&format!("{}__{name}", self.set), verdict);
        let fid = self.fid(name);
        self.rows.push(match verdict.state {
            TagState::Present | TagState::Absent => OwnedFeature::qty(
                self.id,
                self.clock.cutoff_ns,
                fid,
                i64::from(verdict.state == TagState::Present),
                self.clock.now_ns,
                self.quality,
            ),
            TagState::Unknown => {
                OwnedFeature::missing(self.id, self.clock.cutoff_ns, fid, "QTY", self.clock.now_ns)
            }
        });
    }

    fn qty(&mut self, name: &str, value: i64) {
        let fid = self.fid(name);
        self.rows.push(OwnedFeature::qty(
            self.id,
            self.clock.cutoff_ns,
            fid,
            value,
            self.clock.now_ns,
            self.quality,
        ));
    }

    fn stat(&mut self, name: &str, value: Option<f64>) {
        let fid = self.fid(name);
        self.rows.push(match value.filter(|v| v.is_finite()) {
            Some(v) => OwnedFeature::stat(
                self.id,
                self.clock.cutoff_ns,
                fid,
                v,
                self.clock.now_ns,
                self.quality,
            ),
            None => OwnedFeature::missing(
                self.id,
                self.clock.cutoff_ns,
                fid,
                "STAT",
                self.clock.now_ns,
            ),
        });
    }
}

// ── fundamentals ────────────────────────────────────────────────────────────

/// Annual EPS newest first: consecutive fiscal years, one currency, at most
/// [`SUE_MAX_POINTS`] (the legacy `eps_series_annual` stops at the first gap).
pub fn eps_series(annual_newest_first: &[&PeriodRow]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    let mut last: Option<(i32, &str)> = None;
    for row in annual_newest_first {
        let Some(eps) = row.number("eps").filter(|v| v.is_finite()) else {
            break;
        };
        if let Some((year, currency)) = last
            && (year - row.fiscal_year != 1 || currency != row.currency)
        {
            break;
        }
        out.push(eps);
        last = Some((row.fiscal_year, row.currency.as_str()));
        if out.len() == SUE_MAX_POINTS {
            break;
        }
    }
    out
}

/// The `scrin_fund` rows of every instrument with a period knowable at `clock`.
pub fn fund_rows(
    periods: &[PeriodRow],
    clock: Clock,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    report: &mut Report,
) -> Vec<OwnedFeature> {
    let mut by_instrument: BTreeMap<&str, Vec<&PeriodRow>> = BTreeMap::new();
    for row in periods
        .iter()
        .filter(|r| r.ingested_at_ns <= clock.cutoff_ns)
    {
        by_instrument
            .entry(row.instrument_id.as_str())
            .or_default()
            .push(row);
    }
    let mut rows = Vec::new();
    for (ticker, own) in by_instrument {
        let selected = select_periods_for(&own, clock.as_of);
        if selected.is_empty() {
            continue;
        }
        let Some(id) = resolve(ticker, clock.cutoff_ns) else {
            report.unresolved.insert(ticker.to_string());
            continue;
        };
        let mut annual: Vec<&PeriodRow> = selected
            .iter()
            .filter(|r| r.period_type == "ANNUAL")
            .copied()
            .collect();
        annual.sort_by_key(|r| std::cmp::Reverse(r.fiscal_year));
        let quality = if annual.iter().any(|r| r.quality != "HEALTHY") {
            "DEGRADED"
        } else {
            "HEALTHY"
        };
        let mut emit = Emit {
            id: &id,
            set: SET_FUND,
            clock,
            quality,
            rows: &mut rows,
        };
        let score = piotroski::score(&piotroski_inputs(&annual)).ok();
        emit.tag(
            report,
            "fund_quality_strong",
            kernel::fund_quality_strong(score.as_ref().map(|s| (s.f_score, s.coverage))),
        );
        if let Some(s) = &score {
            emit.qty("piotroski_f_score", i64::from(s.f_score));
            emit.qty("piotroski_coverage", i64::from(s.coverage));
        }
        // The analysis keeps three annual periods; the SUE reads up to five (same PIT rule).
        let mut eps_annual: Vec<&PeriodRow> =
            select_periods_limited(&own, clock.as_of, SUE_MAX_POINTS, 0);
        eps_annual.sort_by_key(|r| std::cmp::Reverse(r.fiscal_year));
        let eps = eps_series(&eps_annual);
        let sue = kernel::compute_sue(&eps, &SueParams::default());
        emit.tag(report, "sue_premium", kernel::sue_premium(sue.as_ref()));
        emit.qty("eps_points", i64::try_from(eps.len()).unwrap_or(0));
        if let Some(value) = sue.as_ref().and_then(|s| s.value) {
            emit.stat("sue_value", Some(value));
        }
    }
    rows
}

// ── investor flows (KR) ─────────────────────────────────────────────────────

#[derive(Deserialize)]
struct AccDoc {
    schema: String,
    market: String,
    produced_at_ns: i64,
    instruments: HashMap<String, AccInstrument>,
}

#[derive(Deserialize)]
struct AccInstrument {
    flows: Option<AccFlows>,
}

#[derive(Deserialize)]
struct AccFlows {
    status: String,
    quality: Option<String>,
    records: Option<Vec<FlowRecord>>,
}

#[derive(Deserialize)]
struct FlowRecord {
    date: String,
    foreign: Option<f64>,
    institution: Option<f64>,
}

/// The newest `<date>.<produced_ns>.acc_inputs.v1.json` in `dir` produced by `cutoff_ns`.
pub fn pick_acc_inputs(dir: &Path, cutoff_ns: i64) -> Result<Option<(PathBuf, i64)>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut best: Option<(PathBuf, i64)> = None;
    for entry in entries {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".acc_inputs.v1.json") else {
            continue;
        };
        let Some(ns) = stem.split('.').nth(1).and_then(|s| s.parse::<i64>().ok()) else {
            continue;
        };
        if ns <= cutoff_ns && best.as_ref().is_none_or(|(_, b)| ns > *b) {
            best = Some((path, ns));
        }
    }
    Ok(best)
}

fn iso_day(text: &str) -> Option<i32> {
    crate::time::parse_date(text).ok()
}

/// The `scrin_flow` rows from one `acc_inputs.v1` KR document.
///
/// # Errors
///
/// A document that is not `acc_inputs.v1` for KR, or not produced by the cutoff.
pub fn flow_rows(
    doc_json: &[u8],
    clock: Clock,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    report: &mut Report,
) -> Result<Vec<OwnedFeature>> {
    let doc: AccDoc =
        serde_json::from_slice(doc_json).map_err(|e| invalid(format!("acc_inputs: {e}")))?;
    if doc.schema != "acc_inputs.v1" || doc.market != "KR" {
        return Err(invalid(format!(
            "acc_inputs: schema {:?} market {:?} — expected acc_inputs.v1 KR",
            doc.schema, doc.market
        )));
    }
    if doc.produced_at_ns > clock.cutoff_ns {
        return Err(invalid("acc_inputs: produced after the cutoff"));
    }
    let mut rows = Vec::new();
    let mut tickers: Vec<&String> = doc.instruments.keys().collect();
    tickers.sort();
    for ticker in tickers {
        let Some(flows) = &doc.instruments[ticker].flows else {
            continue;
        };
        let Some(id) = resolve(ticker, clock.cutoff_ns) else {
            report.unresolved.insert(ticker.clone());
            continue;
        };
        let quality = match flows.quality.as_deref() {
            Some("HEALTHY") | None => "HEALTHY",
            _ => "DEGRADED",
        };
        let mut emit = Emit {
            id: &id,
            set: SET_FLOW,
            clock,
            quality,
            rows: &mut rows,
        };
        // Rows on or before the as-of date; the continuous tail after any blank day
        // (a blank is never read as zero — it would cut or join a streak falsely).
        let mut days: Vec<FlowDay> = Vec::new();
        if flows.status == "PRESENT" {
            for record in flows.records.as_deref().unwrap_or(&[]) {
                let Some(date) = iso_day(&record.date).filter(|d| *d <= clock.as_of) else {
                    continue;
                };
                match (record.foreign, record.institution) {
                    (Some(f), Some(i)) if f.is_finite() && i.is_finite() => days.push(FlowDay {
                        date,
                        foreign: f,
                        institution: i,
                    }),
                    _ => days.clear(),
                }
            }
            days.sort_by_key(|d| d.date);
            days.dedup_by_key(|d| d.date);
        }
        let signal = kernel::supply_signal(&days, kernel::SUPPLY_MIN_STREAK);
        let (streak, accel) = kernel::supply_tags(&signal, clock.as_of);
        emit.tag(report, "supply_streak", streak);
        emit.tag(report, "supply_accel", accel);
        if let Some(as_of) = signal.data_as_of {
            emit.qty(
                "combined_streak",
                i64::try_from(signal.combined_streak).unwrap_or(0),
            );
            emit.qty("flows_age_days", i64::from(clock.as_of - as_of));
        }
    }
    Ok(rows)
}

// ── short balance (KR) ──────────────────────────────────────────────────────

#[derive(Deserialize)]
struct BalanceFile {
    published_for: String,
    imported_at_utc: String,
    bars: HashMap<String, Vec<BalanceRecord>>,
}

#[derive(Deserialize)]
struct BalanceRecord {
    date: String,
    short_ratio_pct: Option<f64>,
}

fn yyyymmdd(text: &str) -> Option<i32> {
    if text.len() != 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    iso_day(&format!("{}-{}-{}", &text[..4], &text[4..6], &text[6..]))
}

fn utc_ns(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|t| t.timestamp_nanos_opt())
}

/// The `scrin_short` KR rows from the balance ledger directory.
///
/// # Errors
///
/// An unreadable or malformed balance file (named).
pub fn kr_short_rows(
    dir: &Path,
    clock: Clock,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    report: &mut Report,
) -> Result<Vec<OwnedFeature>> {
    let mut files: Vec<(i32, PathBuf)> = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries {
                let path = entry?.path();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if let Some(day) = name
                    .strip_prefix("KR_short_balance_")
                    .and_then(|s| s.strip_suffix(".json"))
                    .and_then(yyyymmdd)
                    && day <= clock.as_of
                {
                    files.push((day, path));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    files.sort();
    let skip = files.len().saturating_sub(SHORT_FILES);
    let mut series: BTreeMap<String, BTreeMap<i32, f64>> = BTreeMap::new();
    let mut read = 0usize;
    for (_, path) in &files[skip..] {
        let bytes = std::fs::read(path)?;
        let file: BalanceFile = serde_json::from_slice(&bytes)
            .map_err(|e| invalid(format!("{}: {e}", path.display())))?;
        let imported = utc_ns(&file.imported_at_utc)
            .ok_or_else(|| invalid(format!("{}: imported_at_utc unreadable", path.display())))?;
        let published = yyyymmdd(&file.published_for);
        if imported > clock.cutoff_ns || published.is_none_or(|d| d > clock.as_of) {
            continue;
        }
        read += 1;
        for (ticker, records) in file.bars {
            let entry = series.entry(ticker).or_default();
            for record in records {
                if let (Some(day), Some(ratio)) = (yyyymmdd(&record.date), record.short_ratio_pct)
                    && day <= clock.as_of
                {
                    entry.entry(day).or_insert(ratio);
                }
            }
        }
    }
    report.notes.push(format!(
        "kr short balance: {read} publication file(s) read of {} on or before the as-of date",
        files.len()
    ));
    // KRX's balance calendar as the cutoff knows it: every day any instrument has a
    // balance in the files read. "Five observations back" counts these days, so an
    // instrument missing one cannot stretch its window (the FINRA rule, 대표님
    // 2026-10-10).
    let calendar: Vec<i32> = series
        .values()
        .flat_map(|by_day| by_day.keys().copied())
        .collect::<BTreeSet<i32>>()
        .into_iter()
        .collect();
    let mut rows = Vec::new();
    for (ticker, by_day) in series {
        let Some(id) = resolve(&ticker, clock.cutoff_ns) else {
            report.unresolved.insert(ticker);
            continue;
        };
        let days: Vec<BalanceDay> = by_day
            .into_iter()
            .map(|(date, level)| BalanceDay { date, level })
            .collect();
        let Some(latest) = days.last() else {
            continue;
        };
        let at = calendar.partition_point(|d| *d < latest.date);
        let window: Option<&[i32]> = at
            .checked_sub(kernel::SHORT_LOOKBACK)
            .map(|start| &calendar[start..=at]);
        let in_window: Vec<BalanceDay> = window.map_or_else(Vec::new, |w| {
            days.iter()
                .filter(|d| w.binary_search(&d.date).is_ok())
                .copied()
                .collect()
        });
        // A hole inside the instrument's own span is a gap; a span that starts after
        // the window does is a short history (the kernel says so on fewer rows).
        let gap = window.is_some_and(|w| in_window.len() != w.len() && days[0].date <= w[0]);
        let signal = kernel::short_signal(
            if window.is_some() { &in_window } else { &days },
            kernel::SHORT_LOOKBACK,
        );
        let mut emit = Emit {
            id: &id,
            set: SET_SHORT,
            clock,
            quality: "HEALTHY",
            rows: &mut rows,
        };
        let held = |v: TagVerdict| {
            if gap && v.reason != Some(kernel::reasons::BALANCE_STALE) {
                TagVerdict::unknown(KRX_BALANCE_GAP)
            } else {
                v
            }
        };
        let verdict = held(kernel::short_cover(&signal, clock.as_of));
        emit.tag(report, "short_cover", verdict);
        emit.tag(
            report,
            "short_surge",
            held(kernel::short_surge(&signal, clock.as_of)),
        );
        if verdict.state != TagState::Unknown {
            emit.stat("short_rel_change", signal.rel_change);
        }
    }
    Ok(rows)
}

// ── short-surge proxy (KR, DAT-27) ──────────────────────────────────────────

/// Committed rows of `set` in `market` for every month touching `[from, to]`
/// (market-local days).
fn read_set_months(
    features_root: &Path,
    market: MarketId,
    set: &str,
    from: i32,
    to: i32,
) -> Result<Vec<RecordBatch>> {
    let tz = market_tz(market.code())?;
    let mut months: BTreeSet<String> = BTreeSet::new();
    for day in from..=to + 1 {
        if let Some(ns) = day_start_ns(tz, day) {
            months.insert(month_of(ns)?);
        }
    }
    let mut out = Vec::new();
    for month in months {
        let partition = instrument_features_segment(market, set, &month);
        if let Some((_, batches)) = read_committed(features_root, FEATURES_DATASET, &partition)? {
            out.extend(batches);
        }
    }
    Ok(out)
}

/// The lending and short-sale cells of one KIS business day.
#[derive(Clone, Copy, Debug, Default)]
struct ProxyCells {
    balance: Option<f64>,
    new: Option<f64>,
    redeem: Option<f64>,
    short: Option<f64>,
    volume: Option<f64>,
}

/// A KIS cell as the research parser read it: a blank (`MISSING`) or negative
/// value is `None`, never zero (`kis_research_axes._non_negative`).
fn non_negative(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && *v >= 0.0)
}

/// The `scrin_short` KR proxy rows (`short_surge_proxy`, `short_surge_proxy_pred`)
/// from the `kr_loan` + `kr_ssts` feature rows knowable at the cutoff.
///
/// # Errors
///
/// An unreadable `kr_loan` / `kr_ssts` partition.
pub fn kr_short_proxy_rows(
    features_root: &Path,
    clock: Clock,
    report: &mut Report,
) -> Result<Vec<OwnedFeature>> {
    let from = clock.as_of - PROXY_LOOKBACK_DAYS;
    let mut batches = read_set_months(features_root, MarketId::Kr, SET_KR_LOAN, from, clock.as_of)?;
    batches.extend(read_set_months(
        features_root,
        MarketId::Kr,
        SET_KR_SSTS,
        from,
        clock.as_of,
    )?);
    let rows_in = feature_rows(&batches).map_err(|e| invalid(format!("kr_loan/kr_ssts: {e}")))?;
    let tz = market_tz("KR")?;
    let mut by: BTreeMap<&str, BTreeMap<i32, ProxyCells>> = BTreeMap::new();
    let mut read = 0usize;
    for row in &rows_in {
        if row.available_at_ns > clock.cutoff_ns || row.ts_ns > clock.cutoff_ns {
            continue;
        }
        let Some(day) = session_date(tz, row.ts_ns).map(date32) else {
            continue;
        };
        if day < from || day > clock.as_of {
            continue;
        }
        let cells = by
            .entry(row.instrument_id)
            .or_default()
            .entry(day)
            .or_default();
        let slot = match row.feature_id {
            "kr_loan__rmnd_stcn" => &mut cells.balance,
            "kr_loan__new_stcn" => &mut cells.new,
            "kr_loan__rdmp_stcn" => &mut cells.redeem,
            "kr_ssts__ssts_cntg_qty" => &mut cells.short,
            "kr_ssts__acml_vol" => &mut cells.volume,
            _ => continue,
        };
        // "First receipt stands" at the writer, so one row per cell; keep the first.
        if slot.is_none() {
            *slot = non_negative(row.value);
        }
        read += 1;
    }
    report.notes.push(format!(
        "kr short proxy: {read} kr_loan/kr_ssts cell(s) of {} instrument(s) knowable at the cutoff",
        by.len()
    ));
    let mut rows = Vec::new();
    for (id, days) in by {
        // The research's day sequence = lending rows with a balance (the short-sale
        // row of the same date merged in, absent when KIS sent none).
        let seq: Vec<kernel::LendingDay> = days
            .into_iter()
            .filter_map(|(date, c)| {
                c.balance.map(|balance| kernel::LendingDay {
                    date,
                    balance,
                    new: c.new,
                    redeem: c.redeem,
                    short: c.short,
                    volume: c.volume,
                })
            })
            .collect();
        let signal = kernel::short_surge_proxy(&seq);
        let mut emit = Emit {
            id,
            set: SET_SHORT,
            clock,
            quality: "HEALTHY",
            rows: &mut rows,
        };
        let verdict = kernel::short_surge_proxy_tag(&signal, clock.as_of);
        emit.tag(report, "short_surge_proxy", verdict);
        if verdict.state != TagState::Unknown {
            emit.stat("short_surge_proxy_pred", signal.predicted);
        }
    }
    Ok(rows)
}

// ── short interest (US, FINRA) ──────────────────────────────────────────────

/// Committed `us_shint` rows of the months the variant reads.
fn read_us_shint(features_root: &Path, clock: Clock) -> Result<Vec<RecordBatch>> {
    let mut out = Vec::new();
    let tz = market_tz("US")?;
    let first = clock.as_of - FINRA_MONTHS * 31;
    let mut months: BTreeSet<String> = BTreeSet::new();
    let mut day = first;
    while day <= clock.as_of + 1 {
        if let Some(ns) = day_start_ns(tz, day) {
            months.insert(month_of(ns)?);
        }
        day += 1;
    }
    for month in months {
        let partition = instrument_features_segment(MarketId::Us, "us_shint", &month);
        if let Some((_, batches)) = read_committed(features_root, FEATURES_DATASET, &partition)? {
            out.extend(batches);
        }
    }
    Ok(out)
}

/// The `scrin_short` US rows (the FINRA variant — module doc).
///
/// # Errors
///
/// An unreadable `us_shint` partition.
pub fn us_short_rows(
    features_root: &Path,
    clock: Clock,
    report: &mut Report,
) -> Result<Vec<OwnedFeature>> {
    let batches = read_us_shint(features_root, clock)?;
    let rows_in = feature_rows(&batches).map_err(|e| invalid(format!("us_shint: {e}")))?;
    let tz = market_tz("US")?;
    // instrument → settlement day → (position, split flag)
    let mut series: BTreeMap<&str, BTreeMap<i32, (Option<f64>, bool)>> = BTreeMap::new();
    for row in &rows_in {
        if row.available_at_ns > clock.cutoff_ns || row.ts_ns > clock.cutoff_ns {
            continue;
        }
        let Some(day) = session_date(tz, row.ts_ns).map(date32) else {
            continue;
        };
        let slot = series
            .entry(row.instrument_id)
            .or_default()
            .entry(day)
            .or_insert((None, false));
        match row.feature_id {
            "us_shint__short_position" => {
                if let (Some(raw), Some(scale)) = (row.value_raw, row.value_scale) {
                    slot.0 = Some(raw as f64 / 10f64.powi(i32::from(scale)));
                }
            }
            "us_shint__stock_split" => slot.1 |= row.value.is_some_and(|v| v != 0.0),
            _ => {}
        }
    }
    // FINRA's settlement calendar as the cutoff knows it: every settlement day any
    // instrument reported a position for. "Five reports back" counts these, not the
    // instrument's own rows, so a symbol missing a report does not stretch its window.
    let calendar: Vec<i32> = series
        .values()
        .flat_map(|by_day| {
            by_day
                .iter()
                .filter(|(_, (p, _))| p.is_some())
                .map(|(d, _)| *d)
        })
        .collect::<BTreeSet<i32>>()
        .into_iter()
        .collect();
    let mut rows = Vec::new();
    for (id, by_day) in series {
        let days: Vec<(i32, Option<f64>, bool)> =
            by_day.into_iter().map(|(d, (p, s))| (d, p, s)).collect();
        let positions: Vec<BalanceDay> = days
            .iter()
            .filter_map(|(date, p, _)| p.map(|level| BalanceDay { date: *date, level }))
            .collect();
        let Some(latest) = positions.last() else {
            continue;
        };
        // The change needs the latest report and the one five reports before it (six
        // settlement days); fewer is undecidable, never a change over a shorter span.
        let at = calendar.partition_point(|d| *d < latest.date);
        let window: Option<&[i32]> = at
            .checked_sub(kernel::SHORT_LOOKBACK)
            .map(|start| &calendar[start..=at]);
        let in_window: Vec<BalanceDay> = window.map_or_else(Vec::new, |w| {
            positions
                .iter()
                .filter(|p| w.binary_search(&p.date).is_ok())
                .copied()
                .collect()
        });
        let complete = window.is_some_and(|w| in_window.len() == w.len());
        let window_start = window.map_or(latest.date, |w| w[0]);
        let split = days.iter().any(|(d, _, s)| *s && *d >= window_start);
        let signal = kernel::short_signal(
            if complete { &in_window } else { &positions },
            kernel::SHORT_LOOKBACK,
        );
        let verdict = if window.is_none() {
            TagVerdict::unknown(kernel::reasons::BALANCE_SHORT)
        } else if !complete {
            TagVerdict::unknown(FINRA_SETTLEMENT_GAP)
        } else if split {
            TagVerdict::unknown("FINRA_SPLIT_IN_WINDOW")
        } else if signal
            .data_as_of
            .is_some_and(|d| clock.as_of - d > FINRA_MAX_STALE_DAYS)
        {
            TagVerdict::unknown(kernel::reasons::BALANCE_STALE)
        } else if signal.rel_change.is_none() {
            TagVerdict::unknown(kernel::reasons::BALANCE_SHORT)
        } else {
            TagVerdict::decided(signal.cover_meets)
        };
        let mut emit = Emit {
            id,
            set: SET_SHORT,
            clock,
            quality: "DEGRADED",
            rows: &mut rows,
        };
        emit.tag(report, "short_cover_finra", verdict);
        if verdict.state != TagState::Unknown {
            emit.stat("short_rel_change_finra", signal.rel_change);
        }
    }
    Ok(rows)
}

// ── junk · story (FLOW-1018 §1-1 · §1-3) ────────────────────────────────────

/// The symbol-master naming the theme funds resolve under (the runner's
/// `runner_inputs::SYMBOL_PROVIDER`).
pub const THEME_FUND_PROVIDER: &str = "kis";
/// J3 KR: the DS005 kinds of a dilutive decision (rights, rights + bonus, CB, BW, EB — a bonus
/// issue alone is not one).
pub const DILUTIVE_ENDPOINTS: [&str; 5] = [
    "piicDecsn",
    "pifricDecsn",
    "cvbdIsDecsn",
    "bdwtIsDecsn",
    "exbdIsDecsn",
];
/// `insider_treasury`: the DS005 kind of a direct treasury-share acquisition decision (a trust
/// contract is `tsstkAqTrctrCnsDecsn`, not read).
pub const TREASURY_ENDPOINT: &str = "tsstkAqDecsn";
/// [`TREASURY_ENDPOINT`] as the list `KrEvents::of` reads.
pub const TREASURY_ENDPOINTS: [&str; 1] = [TREASURY_ENDPOINT];
/// `insider_treasury`: the words of a stated purpose (`aq_pp`) that make an acquisition an
/// employee compensation, not a buyback (STRATEGY §3-2 ③).
pub const COMPENSATION_PURPOSE: [&str; 6] = [
    "임직원",
    "상여",
    "보상",
    "스톡옵션",
    "주식매수선택권",
    "우리사주",
];

/// One instrument's rows of a `junk` / `story` set.
struct SetRows<'a> {
    id: &'a str,
    set: &'static str,
    version: &'static str,
    clock: Clock,
    rows: &'a mut Vec<OwnedFeature>,
}

impl SetRows<'_> {
    fn push(&mut self, mut row: OwnedFeature) {
        row.feature_version = self.version;
        self.rows.push(row);
    }

    fn fid(&self, name: &str) -> String {
        format!("{}__{name}", self.set)
    }

    fn qty(&mut self, name: &str, value: i64) {
        let row = OwnedFeature::qty(
            self.id,
            self.clock.cutoff_ns,
            self.fid(name),
            value,
            self.clock.now_ns,
            "HEALTHY",
        );
        self.push(row);
    }

    fn missing(&mut self, name: &str, kind: &'static str) {
        let row = OwnedFeature::missing(
            self.id,
            self.clock.cutoff_ns,
            self.fid(name),
            kind,
            self.clock.now_ns,
        );
        self.push(row);
    }

    /// A `YYYYMMDD` row, when there is a day.
    fn day(&mut self, name: &str, day: Option<i32>) {
        if let Some(value) = day.and_then(crate::screen_sources::yyyymmdd) {
            self.qty(name, value);
        }
    }

    /// A `STAT` reading; a missing one keeps its cause in `first`.
    fn stat(
        &mut self,
        name: &str,
        value: crate::story_inputs::Reading<f64>,
        first: &mut Option<crate::story_inputs::Cause>,
    ) {
        match value {
            Ok(v) if v.is_finite() => {
                let row = OwnedFeature::stat(
                    self.id,
                    self.clock.cutoff_ns,
                    self.fid(name),
                    v,
                    self.clock.now_ns,
                    "HEALTHY",
                );
                self.push(row);
            }
            Ok(_) => {
                self.missing(name, "STAT");
                first.get_or_insert(crate::story_inputs::Cause::InputMissing);
            }
            Err(cause) => {
                self.missing(name, "STAT");
                first.get_or_insert(cause);
            }
        }
    }

    /// A `QTY` reading; a missing one keeps its cause in `first`.
    fn count(
        &mut self,
        name: &str,
        value: crate::story_inputs::Reading<i64>,
        first: &mut Option<crate::story_inputs::Cause>,
    ) {
        match value {
            Ok(v) => self.qty(name, v),
            Err(cause) => {
                self.missing(name, "QTY");
                first.get_or_insert(cause);
            }
        }
    }

    /// A 1/0 reading.
    fn flag(
        &mut self,
        name: &str,
        value: crate::story_inputs::Reading<bool>,
        first: &mut Option<crate::story_inputs::Cause>,
    ) {
        self.count(name, value.map(i64::from), first);
    }

    /// A story component's `<component>_cause` row when one of its values is missing, counted in
    /// the report either way.
    fn cause(
        &mut self,
        report: &mut Report,
        component: &str,
        first: Option<crate::story_inputs::Cause>,
    ) {
        let feature = self.fid(component);
        match first {
            Some(cause) => {
                self.qty(&format!("{component}_cause"), cause.code());
                *report
                    .unknown
                    .entry(feature)
                    .or_default()
                    .entry(cause.name().to_string())
                    .or_default() += 1;
            }
            None => report.decided.entry(feature).or_default().0 += 1,
        }
    }

    /// The `scrin_junk` rows of the eight verdicts, counted in the report.
    fn junk(
        &mut self,
        report: &mut Report,
        session_key: i64,
        verdicts: &[crate::junk::Verdict; 8],
    ) {
        use crate::junk::{JUNK_RULE_CODE, RULES, unjudged_code};
        self.qty("session", session_key);
        self.qty("rule", JUNK_RULE_CODE);
        for (n, ((field, _), verdict)) in RULES.iter().zip(verdicts).enumerate() {
            let feature = self.fid(field);
            match verdict.hit {
                Some(hit) => {
                    self.qty(field, i64::from(hit));
                    let slot = report.decided.entry(feature).or_default();
                    if hit {
                        slot.0 += 1;
                    } else {
                        slot.1 += 1;
                    }
                }
                None => {
                    self.missing(field, "QTY");
                    *report
                        .unknown
                        .entry(feature)
                        .or_default()
                        .entry(unjudged_code(n + 1, verdict.cause))
                        .or_default() += 1;
                }
            }
            self.qty(&format!("{field}_cause"), verdict.cause.code());
            self.day(&format!("{field}_as_of"), verdict.as_of);
        }
    }
}

/// The windows the junk rules read (`Date32`, each from its first day through the as-of date).
#[derive(Clone, Copy, Debug)]
struct Windows {
    j3: i32,
    j4: i32,
    j5: i32,
    j6: i32,
    shares: i32,
}

/// What one instrument brings to the two families.
struct Facts<'a> {
    ticker: &'a str,
    id: &'a str,
    lane: &'a crate::screen_sources::Lane,
    latest: Option<&'a crate::junk::AnnualFacts>,
    prior: Option<&'a crate::junk::AnnualFacts>,
    balance: Option<&'a crate::junk::Balance>,
    periods: &'a [&'a PeriodRow],
    /// Earnings yield and its percentile in the market.
    earn_yield: crate::story_inputs::Reading<f64>,
    ey_pctile: Option<f64>,
}

/// The theme baskets as the story reads them: every theme's basket return (index = theme) and
/// each ticker's memberships `(theme, weight_bp)`.
type ThemeBook = (Vec<Option<f64>>, HashMap<String, Vec<(usize, i64)>>);

/// The market's sources for the two families ([`crate::screen_sources`]).
struct Inputs {
    market: MarketId,
    as_of: i32,
    session: i32,
    sessions: Vec<i32>,
    windows: Windows,
    events: Option<crate::screen_sources::KrEvents>,
    dart: Option<crate::screen_sources::DartTitles>,
    status: Option<crate::screen_sources::StatusHistory>,
    actions: HashMap<String, Vec<i32>>,
    reference: crate::screen_sources::Reference,
    news: Option<crate::screen_sources::NewsBook>,
    surprises: Option<HashMap<String, Vec<crate::consensus::ConsensusRow>>>,
    /// KR house estimates by ticker and the first receipt of any (`None` = not collected).
    kr_estimates: Option<crate::screen_sources::ConsensusBook>,
    flows: Option<crate::screen_sources::FlowNets>,
    /// US filings and filer reads (`None` = not collected).
    sec: Option<crate::screen_sources::SecBook>,
    /// US 8-K 3.01 readings: accession → reading.
    readings_301: HashMap<String, String>,
    /// US dei share counts by ticker (`None` = not collected).
    dei: Option<crate::screen_sources::DeiCounts>,
    /// US Form 4 trades by ticker, the scope (`None` = not collected).
    form4: Option<crate::screen_sources::Form4Trades>,
    themes: std::result::Result<ThemeBook, crate::story_inputs::Cause>,
    theme_as_of: Option<i32>,
    cutoff_ns: i64,
}

impl Inputs {
    fn kr(&self) -> bool {
        self.market == MarketId::Kr
    }

    /// A junk feed's coverage from the DART list (KR).
    fn dart_coverage(&self) -> crate::junk::Coverage {
        use crate::junk::{Cause, Coverage};
        match &self.dart {
            None => Coverage::Unjudged(Cause::SourceNotActive),
            Some(dart) => dart
                .since
                .map_or(Coverage::Unjudged(Cause::WindowShort), Coverage::Since),
        }
    }

    /// The DART list titles of `ticker` that `keep` admits, as a junk feed.
    fn dart_feed(&self, ticker: &str, keep: &dyn Fn(&str) -> bool) -> crate::junk::Feed {
        crate::junk::Feed {
            coverage: self.dart_coverage(),
            days: self
                .dart
                .iter()
                .flat_map(|d| d.by_ticker.get(ticker))
                .flatten()
                .filter(|f| keep(f.title.as_str()))
                .map(|f| f.day)
                .collect(),
        }
    }

    /// The filer of a US ticker (its latest `sec_filers` read's tickers).
    fn cik(&self, ticker: &str) -> Option<i64> {
        self.sec
            .as_ref()
            .and_then(|b| b.cik_of.get(ticker).copied())
    }

    /// A US junk feed of `ticker`'s filings from `from` that `keep` admits, covered as the filer's
    /// read covers it (`sec_filings::window_read`).
    fn sec_feed(
        &self,
        ticker: &str,
        from: i32,
        keep: &dyn Fn(&crate::screen_sources::SecFiling) -> bool,
    ) -> crate::junk::Feed {
        use crate::junk::{Cause, Coverage, Feed, sec_window_cause};
        let Some(book) = &self.sec else {
            return Feed {
                coverage: Coverage::Unjudged(Cause::SourceNotActive),
                days: Vec::new(),
            };
        };
        let cik = self.cik(ticker);
        Feed {
            coverage: match book.window(cik, from, self.cutoff_ns) {
                Ok(day) => Coverage::Since(day),
                Err(cause) => Coverage::Unjudged(sec_window_cause(cause)),
            },
            days: book
                .of(cik, from)
                .filter(|f| keep(f))
                .map(|f| f.day)
                .collect(),
        }
    }

    /// The dei share count of `ticker` over `months` ([`crate::screen_sources::dei_change`]).
    fn dei_shares(&self, ticker: &str, months: u32) -> crate::junk::Shares {
        match &self.dei {
            None => crate::junk::Shares::Unjudged(crate::junk::Cause::SourceNotActive),
            Some(map) => crate::screen_sources::dei_change(
                map.get(ticker).map(Vec::as_slice),
                self.as_of,
                months,
            ),
        }
    }

    /// J4 US: an 8-K 3.01 in the window read (the 8-K events' `item_301`) as a deficiency or
    /// delisting notice holds; a 3.01 not read leaves the rule unjudged (`LISTING_NOTICE_UNREAD`)
    /// unless another holds; none over a covered window passes.
    fn j4_us(&self, ticker: &str, from: i32) -> crate::junk::Verdict {
        use crate::junk::{Cause, Coverage, Verdict};
        use stock_strategy::disclosure::{categories_8k, listing_reading_suffix};
        let feed = self.sec_feed(ticker, from, &|_| false);
        let mut hit: Option<i32> = None;
        let mut unread = false;
        if let Some(book) = &self.sec {
            for filing in book.of(self.cik(ticker), from) {
                let names_301 = filing
                    .text
                    .split_once(':')
                    .is_some_and(|(_, items)| items.split(',').any(|i| i.trim() == "3.01"));
                if !names_301 {
                    continue;
                }
                match self.readings_301.get(&filing.accession) {
                    None => unread = true,
                    Some(reading) => {
                        let text = format!("{}{}", filing.text, listing_reading_suffix(reading));
                        if categories_8k(&text).is_some_and(|c| c.contains(&"delisting")) {
                            hit = Some(hit.map_or(filing.day, |d: i32| d.max(filing.day)));
                        }
                    }
                }
            }
        }
        match (hit, feed.coverage) {
            (Some(day), _) => Verdict::holds(Cause::DesignationFiling, Some(day)),
            (None, Coverage::Unjudged(cause)) => Verdict::unjudged(cause, None),
            (None, Coverage::Since(_)) if unread => {
                Verdict::unjudged(Cause::ListingNoticeUnread, Some(self.as_of))
            }
            (None, Coverage::Since(_)) => Verdict::passes(Cause::UnderThreshold, Some(self.as_of)),
        }
    }

    /// J8 US: the SIC code of the filer's latest read.
    fn sic(&self, ticker: &str) -> crate::junk::Sic {
        use crate::junk::{Cause, Sic};
        let Some(book) = &self.sec else {
            return Sic::Unjudged(Cause::SourceNotActive);
        };
        match self.cik(ticker).and_then(|cik| book.latest.get(&cik)) {
            None => Sic::Unjudged(Cause::SecFilerNotRead),
            Some(read) => read
                .sic
                .as_deref()
                .and_then(|code| code.trim().parse::<u32>().ok())
                .map_or(Sic::Unjudged(Cause::SicNotStated), Sic::Known),
        }
    }

    /// The eight junk verdicts of one instrument.
    fn junk(&self, f: &Facts<'_>) -> [crate::junk::Verdict; 8] {
        use crate::junk::{
            self, Cause, Coverage, Feed, J3_KR_SHARES_GROWTH, J3_MIN_FILINGS, J3_US_SHARES_YOY,
            J6_KR_MIN_FILINGS, Sic, count_in_window, either_leg, either_source, shares_leg,
        };
        let w = self.windows;
        let to = self.as_of;
        let action_days: &[i32] = self
            .actions
            .get(f.id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let (j3, j4, j5, j6) = if self.kr() {
            let shares = self.reference.shares_change(f.ticker, w.shares, to);
            let events = self.events.as_ref();
            let days: Vec<i32> = events
                .into_iter()
                .flat_map(|e| e.of(f.id, &DILUTIVE_ENDPOINTS))
                .map(|e| e.day)
                .collect();
            let since = DILUTIVE_ENDPOINTS
                .iter()
                .map(|endpoint| events.and_then(|e| e.since(endpoint)))
                .try_fold(i32::MIN, |held, since| since.map(|s| held.max(s)));
            let count = count_in_window(
                &Feed {
                    coverage: since
                        .map_or(Coverage::Unjudged(Cause::SourceNotActive), Coverage::Since),
                    days,
                },
                w.j3,
                to,
                J3_MIN_FILINGS,
                Cause::DilutionFilings,
            );
            let j3 = either_leg(count, shares_leg(shares, action_days, J3_KR_SHARES_GROWTH));
            let observed = Feed {
                coverage: self
                    .status
                    .as_ref()
                    .and_then(|s| s.since)
                    .map_or(Coverage::Unjudged(Cause::SourceNotActive), Coverage::Since),
                days: self
                    .status
                    .as_ref()
                    .and_then(|s| s.designated.get(f.id))
                    .cloned()
                    .unwrap_or_default(),
            };
            let j4 = either_source(
                count_in_window(&observed, w.j4, to, 1, Cause::DesignationObserved),
                count_in_window(
                    &self.dart_feed(f.ticker, &crate::screen_sources::designation_title),
                    w.j4,
                    to,
                    1,
                    Cause::DesignationFiling,
                ),
            );
            let audit = |title: &str| {
                let c = stock_strategy::disclosure::classify(title);
                c.category == "audit_rejection" && !c.reversed
            };
            let j5 = count_in_window(
                &self.dart_feed(f.ticker, &audit),
                w.j5,
                to,
                1,
                Cause::AuditFiling,
            );
            let j6 = count_in_window(
                &self.dart_feed(f.ticker, &crate::screen_sources::control_change_title),
                w.j6,
                to,
                J6_KR_MIN_FILINGS,
                Cause::ControlChanges,
            );
            (j3, j4, j5, j6)
        } else {
            // US (lead decision 10-18): dei shares +20 % a year, or 3+ offerings / 8-K 3.02 in 24
            // months with dei shares +10 % over them (`junk::j3_us`).
            use stock_strategy::disclosure::{CONTROL_CHANGE, categories_8k, sec_offering};
            let has = |f: &crate::screen_sources::SecFiling, category: &str| {
                categories_8k(&f.text).is_some_and(|c| c.contains(&category))
            };
            let dilutive = |f: &crate::screen_sources::SecFiling| {
                sec_offering(&f.text).is_some() || has(f, "rights_issue")
            };
            let count = count_in_window(
                &self.sec_feed(f.ticker, w.j3, &dilutive),
                w.j3,
                to,
                J3_MIN_FILINGS,
                Cause::DilutionFilings,
            );
            let j3 = junk::j3_us(
                shares_leg(
                    self.dei_shares(f.ticker, junk::J3_US_SHARES_MONTHS),
                    action_days,
                    J3_US_SHARES_YOY,
                ),
                count,
                shares_leg(
                    self.dei_shares(f.ticker, junk::J3_WINDOW_MONTHS),
                    action_days,
                    junk::J3_US_OFFERING_SHARES_GROWTH,
                ),
            );
            let audit = |f: &crate::screen_sources::SecFiling| has(f, "audit_rejection");
            let control = |f: &crate::screen_sources::SecFiling| has(f, CONTROL_CHANGE);
            (
                j3,
                self.j4_us(f.ticker, w.j4),
                count_in_window(
                    &self.sec_feed(f.ticker, w.j5, &audit),
                    w.j5,
                    to,
                    1,
                    Cause::AuditFiling,
                ),
                count_in_window(
                    &self.sec_feed(f.ticker, w.j6, &control),
                    w.j6,
                    to,
                    junk::J6_US_MIN_FILINGS,
                    Cause::ControlChanges,
                ),
            )
        };
        [
            junk::j1(f.latest, f.prior),
            junk::j2(self.market, f.balance, f.latest),
            j3,
            j4,
            j5,
            j6,
            junk::j7(f.lane.drawdown, self.session, f.latest, f.prior),
            junk::j8(
                self.market,
                f.lane.last,
                self.reference
                    .names
                    .get(f.ticker)
                    .map(String::as_str)
                    .or_else(|| self.filer_name(f.ticker)),
                if self.kr() {
                    Sic::Unjudged(Cause::SourceNotActive)
                } else {
                    self.sic(f.ticker)
                },
            ),
        ]
    }

    /// The filer's name of a US ticker (its latest read).
    fn filer_name(&self, ticker: &str) -> Option<&str> {
        let book = self.sec.as_ref()?;
        book.latest.get(&self.cik(ticker)?)?.name.as_deref()
    }

    /// The US filings of one instrument the story reads, from `from`: a positive and a negative
    /// entry per filing where it has one (8-K 1.01 `major_contract` +20 for the catalyst; the
    /// primary classification or a counted offering for the adverse filings).
    fn us_filings(&self, ticker: &str, from: i32) -> Vec<crate::story_inputs::Classified> {
        use stock_strategy::disclosure::{categories_8k, classify, classify_offering};
        let Some(book) = &self.sec else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for filing in book.of(self.cik(ticker), from) {
            if categories_8k(&filing.text).is_some_and(|c| c.contains(&"major_contract")) {
                out.push(crate::story_inputs::Classified {
                    day: filing.day,
                    severity: 20,
                });
            }
            let severity = classify_offering(&filing.text)
                .map_or_else(|| classify(&filing.text).severity, |c| c.severity);
            if severity < 0 {
                out.push(crate::story_inputs::Classified {
                    day: filing.day,
                    severity,
                });
            }
        }
        out
    }

    /// The KR filings of one instrument the story reads: the DART list's and the DS005
    /// decisions, each receipt once.
    fn kr_filings(&self, ticker: &str, id: &str) -> Vec<crate::story_inputs::Classified> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut out = Vec::new();
        let dart = self
            .dart
            .iter()
            .flat_map(|d| d.by_ticker.get(ticker))
            .flatten();
        let events = self.events.iter().flat_map(|e| e.by_id.get(id)).flatten();
        for filing in dart.chain(events) {
            if seen.insert(filing.receipt.as_str()) {
                out.push(crate::story_inputs::Classified {
                    day: filing.day,
                    severity: filing.severity(),
                });
            }
        }
        out
    }

    /// The story feeds' coverage: the DART list's (KR), else not collected.
    fn story_coverage(&self) -> crate::story_inputs::FeedCoverage {
        use crate::story_inputs::Cause;
        match &self.dart {
            None => Err(Cause::SourceNotActive),
            Some(dart) => dart.since.ok_or(Cause::WindowShort),
        }
    }

    /// The `scrin_story` rows of one instrument (module doc of [`crate::story_inputs`]).
    fn story(&self, f: &Facts<'_>, e: &mut SetRows<'_>, report: &mut Report, session_key: i64) {
        use crate::story_inputs::{self as story, Cause, FLOW_LONG, Surprise};
        e.qty("session", session_key);
        e.qty("rule", story::STORY_RULE_CODE);
        // earn_growth
        let eg = story::earn_growth(f.periods, self.as_of, self.cutoff_ns);
        let mut first = None;
        e.stat("eg_oi_yoy_pct", eg.oi_yoy_pct, &mut first);
        e.stat("eg_rev_yoy_pct", eg.rev_yoy_pct, &mut first);
        e.flag("eg_turnaround", eg.turnaround, &mut first);
        if let Some((year, quarter)) = eg.period {
            e.qty("eg_period", i64::from(year) * 10 + i64::from(quarter));
        }
        e.day("eg_as_of", eg.as_of);
        e.cause(report, "eg", first);
        // earn_surprise
        let none = |cause: Cause| Surprise {
            surprise_pct: Err(cause),
            period_end: None,
            as_of: None,
        };
        let es = match (&self.surprises, self.kr()) {
            (_, true) => {
                let (rows, since): (Vec<&crate::consensus::ConsensusRow>, Option<i64>) =
                    match &self.kr_estimates {
                        None => (Vec::new(), None),
                        Some((map, since)) => (
                            map.get(f.ticker)
                                .map(|rows| rows.iter().collect())
                                .unwrap_or_default(),
                            *since,
                        ),
                    };
                story::kr_surprise(&rows, f.latest, since, self.as_of, self.cutoff_ns)
            }
            (None, false) => none(Cause::SourceNotActive),
            (Some(map), false) => {
                let rows: Vec<&crate::consensus::ConsensusRow> = map
                    .get(f.ticker)
                    .map(|rows| rows.iter().collect())
                    .unwrap_or_default();
                story::earn_surprise(&rows, self.as_of, self.cutoff_ns)
            }
        };
        let mut first = None;
        e.stat("es_surprise_pct", es.surprise_pct, &mut first);
        e.day("es_period_end", es.period_end);
        e.day("es_as_of", es.as_of);
        e.cause(report, "es", first);
        // catalyst_filing · adverse_clear: one KR filing list.
        let reach = self.as_of - story::ADVERSE_DAYS;
        let (filings, coverage) = if self.kr() {
            (self.kr_filings(f.ticker, f.id), self.story_coverage())
        } else {
            let coverage = match &self.sec {
                None => Err(Cause::SourceNotActive),
                Some(book) => book
                    .window(self.cik(f.ticker), reach, self.cutoff_ns)
                    .map_err(story::sec_window_cause),
            };
            (self.us_filings(f.ticker, reach), coverage)
        };
        let cf = story::catalyst(&filings, coverage, &self.sessions);
        let mut first = None;
        e.count("cf_severity", cf.severity, &mut first);
        if let Some(age) = cf.age {
            e.qty("cf_age", age);
        }
        if let Some(count) = cf.count {
            e.qty("cf_count", count);
        }
        e.day("cf_as_of", cf.as_of);
        e.cause(report, "cf", first);
        // news_tone — US only: KR writes no row (lead 2026-10-19 (b), Naver terms K1 2.3: a count
        // of a Naver item may not outlive it, so the runner counts the held items at the decision —
        // `story_inputs::kr_news_tone`).
        if !self.kr() {
            let tone = match &self.news {
                Some(book) if book.rows > 0 => {
                    let empty = crate::screen_sources::TickerNews::default();
                    let own = book.by_ticker.get(f.ticker).unwrap_or(&empty);
                    let newest = own
                        .reads
                        .iter()
                        .map(|(day, _)| *day)
                        .filter(|day| *day <= self.as_of)
                        .max();
                    let covered = story::covered_days(&own.reads, self.as_of);
                    let (_, tones) = news_days(own, &covered, None);
                    story::news_tone(&tones, newest, self.as_of)
                }
                _ => story::NewsTone {
                    recent: Err(Cause::SourceNotActive),
                    base: Err(Cause::SourceNotActive),
                    as_of: None,
                },
            };
            let mut first = None;
            e.day("ns_as_of", tone.as_of);
            e.count("ns_good_3d", tone.recent.map(|c| c.good), &mut first);
            e.count("ns_bad_3d", tone.recent.map(|c| c.bad), &mut first);
            e.count("ns_neutral_3d", tone.recent.map(|c| c.neutral), &mut first);
            e.qty("ns_tone_rule", crate::news_tone::RULE_CODE);
            e.cause(report, "ns", first);
        }
        // theme_lead
        let mut first = None;
        match &self.themes {
            Ok((returns, memberships)) => {
                let own: &[(usize, i64)] = memberships
                    .get(f.ticker)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let lead = story::theme_lead(own, returns);
                e.qty("tl_themes", lead.themes);
                e.stat("tl_top_pct", lead.top_pct, &mut first);
                if let Some(ret) = lead.ret20_pct {
                    e.stat("tl_theme_ret20_pct", Ok(ret), &mut first);
                }
                if let Some(weight) = lead.weight_bp {
                    e.qty("tl_weight_bp", weight);
                }
            }
            Err(cause) => {
                e.missing("tl_themes", "QTY");
                e.stat("tl_top_pct", Err(*cause), &mut first);
            }
        }
        e.day("tl_as_of", self.theme_as_of);
        e.cause(report, "tl", first);
        // smart_money_flow
        let mut first = None;
        if self.kr() {
            let unknown = |cause: Cause| vec![Err(cause); FLOW_LONG];
            let nets = match &self.flows {
                Some(map) => map
                    .get(f.ticker)
                    .cloned()
                    .unwrap_or_else(|| unknown(Cause::FlowNotIngested)),
                None => unknown(Cause::SourceNotActive),
            };
            let sm = story::smart_money(&nets, f.lane.adv20);
            e.stat("sm_net5_adv_pct", sm.net5_adv_pct, &mut first);
            e.stat("sm_net20_adv_pct", sm.net20_adv_pct, &mut first);
            e.count("sm_streak", sm.streak, &mut first);
            e.day("sm_flow_as_of", self.sessions.last().copied());
        } else {
            // 13F quarterly holdings: `sec_13f_holdings.v1` holds nothing yet.
            e.stat("sm_13f_change_pct", Err(Cause::SourceNotActive), &mut first);
        }
        e.cause(report, "sm_flow", first);
        let mut first = None;
        e.stat("sm_ud_ratio50", f.lane.ud50, &mut first);
        e.cause(report, "sm_ud", first);
        // quality
        let mut first = None;
        e.flag("q_cash_quality", story::cash_quality(f.latest), &mut first);
        e.cause(report, "q_cash", first);
        let mut first = None;
        e.stat("q_earn_yield", f.earn_yield, &mut first);
        let pctile = match (f.ey_pctile, f.earn_yield) {
            (Some(p), _) => Ok(p),
            (None, Err(cause)) => Err(cause),
            (None, Ok(_)) => Err(Cause::InputMissing),
        };
        e.stat("q_ey_pctile", pctile, &mut first);
        e.day("q_as_of", f.latest.map(|a| a.available_date));
        e.cause(report, "q_ey", first);
        // insider_treasury
        let mut first = None;
        let (treasury, day) = if self.kr() {
            let events = self.events.as_ref();
            let days: Vec<i32> = events
                .into_iter()
                .flat_map(|ev| ev.of(f.id, &TREASURY_ENDPOINTS))
                .filter(|filing| {
                    !filing
                        .purpose
                        .as_deref()
                        .is_some_and(|p| COMPENSATION_PURPOSE.iter().any(|w| p.contains(w)))
                })
                .map(|filing| filing.day)
                .collect();
            let coverage = events
                .and_then(|ev| ev.since(TREASURY_ENDPOINT))
                .ok_or(Cause::SourceNotActive);
            story::treasury_buy(&days, coverage, self.as_of)
        } else {
            (Err(Cause::NoMarketWideSource), None)
        };
        e.flag("it_treasury_60d", treasury, &mut first);
        e.day("it_as_of", day);
        e.cause(report, "it_treasury", first);
        let mut first = None;
        let insider = if self.kr() {
            Err(Cause::InsiderKindUnsplit)
        } else {
            match &self.form4 {
                None => Err(Cause::SourceNotActive),
                Some(map) => story::insider_net(map.get(f.ticker).map(Vec::as_slice), self.as_of),
            }
        };
        e.stat("it_insider_net", insider, &mut first);
        e.cause(report, "it_insider", first);
        // adverse_clear (the same filing list and coverage as the catalyst).
        let ac = story::adverse_clear(&filings, coverage, self.as_of);
        let mut first = None;
        e.flag("ac_clear", ac.clear, &mut first);
        if let Some(worst) = ac.worst {
            e.qty("ac_worst", worst);
        }
        if let Some(days) = ac.days {
            e.qty("ac_days", days);
        }
        e.day("ac_as_of", ac.as_of);
        e.cause(report, "ac", first);
    }
}

/// The first day a KR run counts at `as_of`: the [`crate::screen_sources::NAVER_ITEM_DAYS`] whole
/// days it holds (the as-of day included).
pub fn kr_floor(as_of: i32) -> i32 {
    as_of - (crate::screen_sources::NAVER_ITEM_DAYS - 1)
}

/// One name's news days (KR and US, one rule — the screen's story, `news_activity` of both
/// markets): each day of `covered` from `floor` on (KR: [`kr_floor`]; US: none) with the held
/// items published on it and their headlines by tone — nothing stored, nothing older than the
/// days held whole (G2-T4 2026-10-19, Naver terms K1 2.3). Returns the item counts and the tones
/// by day ([`crate::story_inputs::news_windows`] / [`crate::story_inputs::news_tone`]).
#[allow(clippy::type_complexity)]
pub fn news_days(
    own: &crate::screen_sources::TickerNews,
    covered: &BTreeSet<i32>,
    floor: Option<i32>,
) -> (
    BTreeMap<i32, i64>,
    BTreeMap<i32, Option<crate::news_tone::ToneCounts>>,
) {
    use crate::story_inputs as story;
    let days: BTreeSet<i32> = match floor {
        Some(floor) => covered.range(floor..).copied().collect(),
        None => covered.clone(),
    };
    let counts = story::day_counts(&own.published, &days);
    let tones = story::day_tones(&own.toned(), &days)
        .into_iter()
        .map(|(day, tone)| (day, Some(tone)))
        .collect();
    (counts, tones)
}

/// The theme baskets of `market` as of the run ([`crate::theme_baskets::read`]): every theme's
/// 20-session basket return over the lanes read, each ticker's memberships, and the baskets'
/// newest as-of day; `SOURCE_NOT_ACTIVE` when no declared fund of the market could be read.
fn theme_book(
    roots: &Roots,
    market: MarketId,
    clock: Clock,
    daily: &crate::screen_sources::Daily,
    report: &mut Report,
) -> (
    std::result::Result<ThemeBook, crate::story_inputs::Cause>,
    Option<i32>,
) {
    use crate::theme_baskets::{self as tb, Sources};
    let etp = roots.state.join("kr_etp_master.json");
    let at = clock.cutoff_ns;
    let ticker_of = move |master: &stock_symbol::SymbolMaster, id: &str| {
        tb::ticker_at(master, id, MarketId::Us, at)
    };
    let set = tb::read(
        Sources {
            table: &roots.theme_table,
            etp_master: &etp,
            analysis: &roots.analysis,
            canonical: &roots.canonical,
        },
        Some(clock.as_of),
        at,
        THEME_FUND_PROVIDER,
        &ticker_of,
    );
    let code = market.code();
    let declared = set.receipts.iter().filter(|r| r.market == code).count();
    let read = set
        .receipts
        .iter()
        .filter(|r| r.market == code && r.status == "OK")
        .count();
    report.notes.push(format!(
        "story themes {code}: {} themes · {read} of {declared} declared funds read{}",
        set.themes.len(),
        set.blank
            .as_deref()
            .map(|b| format!(" — {b}"))
            .unwrap_or_default()
    ));
    if set.blank.is_some() || !set.read_any(code) {
        return (Err(crate::story_inputs::Cause::SourceNotActive), None);
    }
    let mut returns = Vec::with_capacity(set.themes.len());
    let mut memberships: HashMap<String, Vec<(usize, i64)>> = HashMap::new();
    let mut as_of: Option<i32> = None;
    for (t, theme) in set.themes.iter().enumerate() {
        let part = theme.part(code);
        let members: Vec<(i64, Option<f64>)> = part
            .members
            .iter()
            .map(|m| (m.weight_bp, daily.lanes.get(&m.code).and_then(|l| l.ret20)))
            .collect();
        returns.push(crate::story_inputs::basket_return(&members));
        for m in &part.members {
            memberships
                .entry(m.code.clone())
                .or_default()
                .push((t, m.weight_bp));
        }
        if let Some(day) = part
            .as_of
            .as_deref()
            .and_then(|d| crate::time::parse_date(d).ok())
        {
            as_of = Some(as_of.map_or(day, |held| held.max(day)));
        }
    }
    (Ok((returns, memberships)), as_of)
}

/// The `scrin_junk` and `scrin_story` rows of every lane of `market` at the session (the
/// families' module docs) — of the lanes `only` names alone when it is given ([`story_rows_for`]:
/// every market-wide input — the earnings-yield percentile, the theme ranks — still read over
/// every lane) — with the lineage lines of the inputs read.
///
/// # Errors
///
/// An unreadable input.
#[allow(clippy::too_many_arguments)]
fn junk_story_rows(
    roots: &Roots,
    market: MarketId,
    clock: Clock,
    periods: &[PeriodRow],
    families: Families,
    only: Option<&BTreeSet<String>>,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    report: &mut Report,
) -> Result<(Vec<OwnedFeature>, Vec<String>)> {
    use crate::junk::{self, AnnualFacts, Balance, annual_pair, latest_balance};
    use crate::screen_sources as src;
    use crate::story_inputs as story;
    let code = market.code();
    let kr = market == MarketId::Kr;
    let mut lineage = Vec::new();
    let Some(daily) = src::read_daily(&roots.canonical, market, clock)? else {
        report.notes.push(format!(
            "junk/story {code}: no market session on or before the as-of date — no rows"
        ));
        return Ok((Vec::new(), lineage));
    };
    lineage.push(format!(
        "input:canonical/bars/market={code}/tf=D1:view:{}d",
        src::LONG_READ_DAYS
    ));
    report.notes.push(format!(
        "junk/story {code}: session {} · lanes {} · view refused {} · dd756 second read {} lanes ({} decided)",
        date_label(daily.session),
        daily.lanes.len(),
        daily.refused,
        daily.second_read.0,
        daily.second_read.1
    ));
    let as_of = clock.as_of;
    let window = |months: u32| {
        junk::months_before(as_of, months).ok_or_else(|| invalid("a window out of the calendar"))
    };
    let windows = Windows {
        j3: window(junk::J3_WINDOW_MONTHS)?,
        j4: window(junk::J4_WINDOW_MONTHS)?,
        j5: window(junk::J5_WINDOW_MONTHS)?,
        j6: window(junk::J6_WINDOW_MONTHS)?,
        shares: window(if kr {
            junk::J3_WINDOW_MONTHS
        } else {
            junk::J3_US_SHARES_MONTHS
        })?,
    };
    let reach = windows.j3.min(windows.j5).min(windows.j6);
    let events = if kr {
        let events = src::read_kr_events(&roots.canonical, clock, reach)?;
        lineage.push(format!(
            "input:canonical/events/market=KR/source={}",
            src::DS005_SOURCE
        ));
        report.notes.push(format!(
            "junk/story KR: DS005 rows {} · corporate-action kinds since {} · other kinds since {}",
            events.rows,
            events.since_ca.map_or("none".to_string(), date_label),
            events.since_all.map_or("none".to_string(), date_label)
        ));
        Some(events)
    } else {
        None
    };
    let dart = if kr {
        let dart = src::read_dart(&roots.analysis, clock, reach)?;
        lineage.push("input:analysis/dart_filings/market=KR".to_string());
        report.notes.push(match &dart {
            None => "junk/story KR: dart_filings.v1 not collected (SOURCE_NOT_ACTIVE)".to_string(),
            Some(d) => format!(
                "junk/story KR: dart_filings.v1 months {} · complete since {}",
                d.months_read,
                d.since.map_or("none".to_string(), date_label)
            ),
        });
        dart
    } else {
        None
    };
    let status = if kr && families.junk {
        let status = src::read_kr_status(&roots.features, clock, windows.j4)?;
        lineage.push("input:features/kr_status".to_string());
        report.notes.push(format!(
            "junk KR: kr_status observed since {} · {} instruments designated in the window",
            status.since.map_or("none".to_string(), date_label),
            status.designated.len()
        ));
        Some(status)
    } else {
        None
    };
    let (actions, reference) = if families.junk {
        lineage.push(format!("input:canonical/corporate_actions/market={code}"));
        lineage.push(format!("input:analysis/instrument_reference/market={code}"));
        let reference = src::read_reference(&roots.analysis, market, clock, windows.shares)?;
        report.notes.push(format!(
            "junk {code}: listed shares of {} names from {} · names {}",
            reference.shares.len(),
            reference.first_month.as_deref().unwrap_or("none"),
            reference.names.len()
        ));
        (
            src::share_action_days(&roots.canonical, market, clock.cutoff_ns)?,
            reference,
        )
    } else {
        (HashMap::new(), src::Reference::default())
    };
    // The story's news: US only (KR is counted by the runner at the decision — no row).
    let news = if families.story && !kr {
        let news = src::read_news(
            &roots.analysis,
            market,
            clock,
            &crate::news_relevance::ListedNames::default(),
        )?;
        lineage.push(format!("input:analysis/company_news/market={code}"));
        report.notes.push(format!(
            "story {code}: company_news rows {} · tickers {}",
            news.rows,
            news.by_ticker.len()
        ));
        Some(news)
    } else {
        None
    };
    let surprises = if families.story && !kr {
        let surprises = src::read_consensus(&roots.analysis, market, &src::is_surprise)?;
        lineage.push("input:analysis/consensus/market=US".to_string());
        report.notes.push(match &surprises {
            None => "story US: consensus.v1 not collected (SOURCE_NOT_ACTIVE)".to_string(),
            Some((map, _)) => format!("story US: consensus surprises of {} tickers", map.len()),
        });
        surprises.map(|(map, _)| map)
    } else {
        None
    };
    let kr_estimates = if families.story && kr {
        let estimates = src::read_consensus(&roots.analysis, market, &src::is_kr_estimate)?;
        lineage.push("input:analysis/consensus/market=KR:kis_estimate_perform".to_string());
        report.notes.push(match &estimates {
            None => "story KR: consensus.v1 not collected (SOURCE_NOT_ACTIVE)".to_string(),
            Some((map, since)) => format!(
                "story KR: house EPS estimates of {} tickers, first received {}",
                map.len(),
                since.map_or("never".to_string(), crate::time::iso_utc)
            ),
        });
        estimates
    } else {
        None
    };
    let sec = if kr {
        None
    } else {
        let sec = src::read_sec(&roots.analysis, clock, reach)?;
        lineage.push("input:analysis/sec_filings+sec_filers/market=US".to_string());
        report.notes.push(match &sec {
            None => "junk/story US: sec_filings.v1 not collected (SOURCE_NOT_ACTIVE)".to_string(),
            Some(book) => format!(
                "junk/story US: sec filers read {} · tickers {} · filers with kept filings {}",
                book.latest.len(),
                book.cik_of.len(),
                book.filings.len()
            ),
        });
        sec
    };
    let readings_301 = if !kr && families.junk {
        lineage.push("input:canonical/events/market=US/source=sec_edgar:item_301".to_string());
        src::read_301_readings(&roots.canonical, clock, windows.j4)?
    } else {
        HashMap::new()
    };
    let dei = if !kr && families.junk {
        let dei = src::read_dei(&roots.analysis, clock.cutoff_ns)?;
        lineage.push("input:analysis/sec_facts/market=US:dei".to_string());
        report.notes.push(match &dei {
            None => "junk US: sec_facts.v1 not collected (dei SOURCE_NOT_ACTIVE)".to_string(),
            Some(map) => format!("junk US: dei share counts of {} tickers", map.len()),
        });
        dei
    } else {
        None
    };
    let form4 = if !kr && families.story {
        let form4 = src::read_form4(&roots.analysis, clock)?;
        lineage.push("input:analysis/ownership/market=US:form4".to_string());
        report.notes.push(match &form4 {
            None => "story US: ownership.v1 not collected (SOURCE_NOT_ACTIVE)".to_string(),
            Some(map) => format!("story US: Form 4 scope {} tickers", map.len()),
        });
        form4
    } else {
        None
    };
    let flows = if families.story && kr {
        let flows = src::read_flows(
            &roots.canonical,
            src::flow_sessions(&daily.sessions),
            clock.cutoff_ns,
        )?;
        lineage.push("input:canonical/investor_flows/market=KR:live".to_string());
        report.notes.push(match &flows {
            None => "story KR: investor_flows.v1 holds no month of the window (SOURCE_NOT_ACTIVE)"
                .to_string(),
            Some(map) => format!("story KR: investor flows of {} tickers", map.len()),
        });
        flows
    } else {
        None
    };
    let (themes, theme_as_of) = if families.story {
        lineage.push("input:theme_etf_set.v1+kr_etf_holdings+relations/sec_nport".to_string());
        theme_book(roots, market, clock, &daily, report)
    } else {
        (Err(story::Cause::SourceNotActive), None)
    };
    // Each lane's statements once, then the market's earnings-yield percentiles.
    let mut by_ticker: HashMap<&str, Vec<&PeriodRow>> = HashMap::new();
    for row in periods {
        by_ticker
            .entry(row.instrument_id.as_str())
            .or_default()
            .push(row);
    }
    let empty: Vec<&PeriodRow> = Vec::new();
    let statements: Vec<(Option<AnnualFacts>, Option<AnnualFacts>, Option<Balance>)> = daily
        .lanes
        .keys()
        .map(|ticker| {
            let own = by_ticker.get(ticker.as_str()).unwrap_or(&empty);
            let (latest, prior) = annual_pair(own, as_of, clock.cutoff_ns);
            (latest, prior, latest_balance(own, as_of, clock.cutoff_ns))
        })
        .collect();
    let currency = if kr { "KRW" } else { "USD" };
    let earn_yields: Vec<story::Reading<f64>> = daily
        .lanes
        .values()
        .zip(&statements)
        .map(|(lane, (latest, _, _))| {
            let close = lane
                .last
                .filter(|(day, _)| *day == daily.session)
                .map(|(_, close)| close);
            story::earnings_yield(latest.as_ref(), close, currency)
        })
        .collect();
    let pctiles = crate::selection::pct_rank(
        &earn_yields.iter().map(|r| r.ok()).collect::<Vec<_>>(),
        true,
    );
    let session_key =
        src::yyyymmdd(daily.session).ok_or_else(|| invalid("the session out of the calendar"))?;
    // The 꿀종목 carry (`crate::honey` module doc, "The carry"): the set's newest earlier-session
    // run of each instrument knowable at the cutoff.
    let honey_priors = if families.story {
        let batches = read_set_months(
            &roots.features,
            market,
            crate::honey::SET_HONEY,
            as_of - HONEY_CARRY_DAYS,
            as_of,
        )?;
        let held = feature_rows(&batches).map_err(|e| invalid(format!("scrin_honey: {e}")))?;
        lineage.push(format!("input:features/{}", crate::honey::SET_HONEY));
        crate::honey::priors(
            held.iter()
                .filter(|row| row.available_at_ns <= clock.cutoff_ns)
                .map(|row| {
                    let value = row.value.or_else(|| {
                        row.value_raw.map(|raw| {
                            raw as f64 / 10f64.powi(i32::from(row.value_scale.unwrap_or(0)))
                        })
                    });
                    (row.instrument_id, row.ts_ns, row.feature_id, value)
                }),
            session_key,
        )
    } else {
        BTreeMap::new()
    };
    let inputs = Inputs {
        market,
        as_of,
        session: daily.session,
        sessions: daily.sessions.clone(),
        windows,
        events,
        dart,
        status,
        actions,
        reference,
        news,
        surprises,
        kr_estimates,
        flows,
        sec,
        readings_301,
        dei,
        form4,
        themes,
        theme_as_of,
        cutoff_ns: clock.cutoff_ns,
    };
    let mut rows = Vec::new();
    for (k, (ticker, lane)) in daily.lanes.iter().enumerate() {
        if only.is_some_and(|names| !names.contains(ticker)) {
            continue;
        }
        let Some(id) = resolve(ticker, clock.cutoff_ns) else {
            report.unresolved.insert(ticker.clone());
            continue;
        };
        let (latest, prior, balance) = &statements[k];
        let facts = Facts {
            ticker,
            id: &id,
            lane,
            latest: latest.as_ref(),
            prior: prior.as_ref(),
            balance: balance.as_ref(),
            periods: by_ticker.get(ticker.as_str()).unwrap_or(&empty),
            earn_yield: earn_yields[k],
            ey_pctile: pctiles[k],
        };
        if families.junk {
            let verdicts = inputs.junk(&facts);
            SetRows {
                id: &id,
                set: junk::SET_JUNK,
                version: junk::FEATURE_VERSION,
                clock,
                rows: &mut rows,
            }
            .junk(report, session_key, &verdicts);
        }
        if families.story {
            let from = rows.len();
            let mut e = SetRows {
                id: &id,
                set: story::SET_STORY,
                version: story::FEATURE_VERSION,
                clock,
                rows: &mut rows,
            };
            inputs.story(&facts, &mut e, report, session_key);
            // The 꿀종목 judgement on the rows just written ([`crate::honey`]).
            let columns = crate::honey::run_columns(&rows[from..]);
            crate::honey::rows_of(
                market,
                &id,
                (clock.cutoff_ns, clock.now_ns),
                session_key,
                &columns,
                &lane.price,
                honey_priors.get(&id),
                &mut rows,
            );
        }
    }
    if families.story {
        let listed_id = format!("{}__listed", crate::honey::SET_HONEY);
        let since_id = format!("{}__since", crate::honey::SET_HONEY);
        let judged = rows.iter().filter(|r| r.feature_id == listed_id);
        let listed = judged.clone().filter(|r| r.value_raw == Some(1)).count();
        let carried = rows
            .iter()
            .filter(|r| r.feature_id == since_id)
            .filter(|r| r.value_raw.is_some_and(|since| since < session_key))
            .count();
        report.notes.push(format!(
            "honey {code}: {listed} of {} names graded S (꿀종목), {carried} listed since an \
             earlier session",
            judged.count(),
        ));
    }
    Ok((rows, lineage))
}

// ── run ─────────────────────────────────────────────────────────────────────

/// Where the inputs and the output live.
#[derive(Clone, Debug)]
pub struct Roots {
    /// `<data>/lake/analysis`.
    pub analysis: PathBuf,
    /// `<data>/lake/canonical` (symbol master).
    pub canonical: PathBuf,
    /// `<data>/lake/features` (reads `us_shint`, `kr_loan`, `kr_ssts`; writes the sets).
    pub features: PathBuf,
    /// `<data>/state`.
    pub state: PathBuf,
    /// The theme table (`config/theme_etfs.v1.json` below the repository root,
    /// [`crate::theme_baskets::THEME_CONFIG`]) the `story` family's `theme_lead` reads.
    pub theme_table: PathBuf,
}

/// Which families to produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Families {
    /// `scrin_fund`.
    pub fund: bool,
    /// `scrin_flow` (KR only).
    pub flow: bool,
    /// `scrin_short`.
    pub short: bool,
    /// `scrin_select` (KR only, [`crate::selection`]).
    pub select: bool,
    /// `scrin_junk` ([`crate::junk`]).
    pub junk: bool,
    /// `scrin_story` ([`crate::story_inputs`]).
    pub story: bool,
}

/// Why a `scrin_select` rule is `MISSING`, as the `rule_a_reason` / `rule_b_reason` code, in the
/// order they are decided ([`select_rule_judgement`]).
pub const SELECT_MISSING_REASONS: [(i64, &str); 4] = [
    (1, "outside_population"),
    (2, "no_annual_statement"),
    (3, "financial_input_missing"),
    (4, "no_score"),
];

/// One `scrin_select` rule on one name: decided (`Ok`), or the [`SELECT_MISSING_REASONS`] code
/// and name of why not — outside the population first, then no annual statement known, then the
/// rule's own financial input missing (rule ⓐ `cash_quality`, rule ⓑ `earn_yield`), then no score.
pub fn select_rule_judgement(
    ineligible_bits: i64,
    rule: Option<bool>,
    has_annual: bool,
    input: Option<f64>,
) -> std::result::Result<bool, (i64, &'static str)> {
    let reason = |code: i64| {
        let (code, name) = SELECT_MISSING_REASONS[(code - 1) as usize];
        Err((code, name))
    };
    match (ineligible_bits, rule) {
        (0, Some(present)) => Ok(present),
        (0, None) if !has_annual => reason(2),
        (0, None) if input.is_none() => reason(3),
        (0, None) => reason(4),
        _ => reason(1),
    }
}

/// Calendar days of the `scrin_honey` set read back for the carry (`crate::honey` module doc):
/// the newest earlier run within them (a job stopped longer starts every listed run again).
pub const HONEY_CARRY_DAYS: i32 = 45;

/// Calendar days of `D1` read behind the as-of date for the selection axis
/// ([`crate::selection::HISTORY_SESSIONS`] sessions with holidays of room).
pub const SELECT_LOOKBACK_DAYS: i64 = 480;
/// Calendar days of `D1` read for the D3 filter's drawdown ([`crate::selection::DD_SESSIONS`]
/// sessions ≈ 3.05 KR years, with room). A read of its own so the axis above reads exactly what it
/// read before (a longer window can change which lanes the view refuses).
pub const D3F_LOOKBACK_DAYS: i64 = 1_200;
/// Calendar days of the second read, of only the lanes [`crate::selection::drawdown_wants_history`]
/// names: the drawdown is over the lane's own bars, so a long trading halt needs bars from further
/// back — at 2026-10-08, 29 of the 2,052 lanes the research knew were unknown after the first read
/// (their 756th bar back fell 2019-05 … 2023-06). Ten years for every lane doubled the run's peak
/// working set (989 → 2,028 MiB); the second read of the few is what it needs. A halt longer than
/// this leaves the drawdown unknown, never clear.
pub const D3F_HISTORY_DAYS: i64 = 3_650;
/// `op_profit_pos` / `d3f_hit` unknown reasons.
pub const D3F_NO_ANNUAL: &str = "NO_ANNUAL_OPERATING_PROFIT";
/// `d3f_hit` undecided: neither leg hits and one of them is unknown.
pub const D3F_UNDECIDED: &str = "D3F_LEG_UNKNOWN";

/// The `scrin_select` rows (KR): the selection-quality axis at the last market session on or
/// before the as-of date ([`crate::selection`] — the research's definitions; a rule is
/// `Unknown` outside the population or without its financial input).
///
/// # Errors
///
/// An unreadable `D1` partition or corporate-action basis.
pub fn select_rows(
    roots: &Roots,
    periods: &[PeriodRow],
    clock: Clock,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    report: &mut Report,
) -> Result<Vec<OwnedFeature>> {
    use crate::selection::{self as sel, SET_SELECT};
    let end = crate::time::date_of(clock.as_of).ok_or_else(|| invalid("as-of out of range"))?;
    let start = end - chrono::Duration::days(SELECT_LOOKBACK_DAYS);
    let read = crate::daily_view::read_daily_panel(
        &roots.canonical,
        MarketId::Kr,
        start,
        end,
        None,
        Some(clock.cutoff_ns),
    )?;
    let (lanes, refused) =
        crate::daily_view::view_series(&roots.canonical, MarketId::Kr, &read, clock.cutoff_ns)?;
    if !refused.is_empty() {
        report
            .notes
            .push(format!("select: {} lanes the view refused", refused.len()));
    }
    let mut by_ticker: BTreeMap<String, Vec<&PeriodRow>> = BTreeMap::new();
    for row in periods {
        by_ticker
            .entry(row.instrument_id.clone())
            .or_default()
            .push(row);
    }
    let Some((session, judged)) = sel::judge(&lanes, &by_ticker, clock.as_of, clock.cutoff_ns)
    else {
        report
            .notes
            .push("select: no market session on or before the as-of date — no rows".to_string());
        return Ok(Vec::new());
    };
    let eligible = judged.iter().filter(|j| j.ineligible_bits == 0).count();
    report.notes.push(format!(
        "select: session {session} · lanes {} · eligible {eligible}",
        judged.len()
    ));
    let session_key = i64::from(
        session
            .format("%Y%m%d")
            .to_string()
            .parse::<i32>()
            .unwrap_or(0),
    );
    let drawdowns = d3f_drawdowns(roots, clock, session, report)?;
    let mut rows = Vec::new();
    for j in &judged {
        let Some(id) = resolve(&j.id, clock.cutoff_ns) else {
            report.unresolved.insert(j.id.clone());
            continue;
        };
        let mut emit = Emit {
            id: &id,
            set: SET_SELECT,
            clock,
            quality: "HEALTHY",
            rows: &mut rows,
        };
        emit.qty("session", session_key);
        emit.qty("eligible", i64::from(j.ineligible_bits == 0));
        emit.qty("ineligible_bits", j.ineligible_bits);
        emit.stat("near_high", j.technical.near_high);
        emit.stat("trend_tpl", j.technical.trend_tpl);
        emit.stat("adv20_research", j.technical.adv20_research);
        emit.stat("cash_quality", j.cash_quality);
        emit.stat("earn_yield", j.earn_yield);
        if let Some(a) = &j.annual {
            emit.qty("fund_fiscal_year", i64::from(a.fiscal_year));
            emit.qty("fund_scope", if a.scope == "CONSOLIDATED" { 1 } else { 2 });
        }
        // The D3 filter (observation only): its drawdown, the annual operating profit's sign, the
        // filter (`sel::d3_filter` — undecided is never clear).
        let dd = drawdowns.get(&j.id).copied().flatten();
        emit.stat("dd756", dd);
        let op_pos = j
            .annual
            .as_ref()
            .and_then(|a| a.operating_profit)
            .map(|op| op > 0.0);
        emit.tag(
            report,
            "op_profit_pos",
            op_pos.map_or(TagVerdict::unknown(D3F_NO_ANNUAL), TagVerdict::decided),
        );
        emit.tag(
            report,
            "d3f_hit",
            sel::d3_filter(dd, op_pos)
                .map_or(TagVerdict::unknown(D3F_UNDECIDED), TagVerdict::decided),
        );
        for (pctile, (name, reason_name), rule, input) in [
            (
                ("pctile_a", j.pctile_a),
                ("rule_a_trend_cash", "rule_a_reason"),
                j.rule_a,
                j.cash_quality,
            ),
            (
                ("pctile_b", j.pctile_b),
                ("rule_b_high_value", "rule_b_reason"),
                j.rule_b,
                j.earn_yield,
            ),
        ] {
            emit.stat(pctile.0, pctile.1);
            match select_rule_judgement(j.ineligible_bits, rule, j.annual.is_some(), input) {
                Ok(present) => emit.tag(report, name, TagVerdict::decided(present)),
                Err((code, reason)) => {
                    emit.tag(report, name, TagVerdict::unknown(reason));
                    emit.qty(reason_name, code);
                }
            }
        }
    }
    Ok(rows)
}

/// Each common KR lane's [`crate::selection::drawdown_at`] at `session` on the view as known at
/// the cutoff: every lane over [`D3F_LOOKBACK_DAYS`], then the lanes short of history alone over
/// [`D3F_HISTORY_DAYS`]; a lane the view refuses is absent.
fn d3f_drawdowns(
    roots: &Roots,
    clock: Clock,
    session: chrono::NaiveDate,
    report: &mut Report,
) -> Result<BTreeMap<String, Option<f64>>> {
    use crate::selection as sel;
    let end = crate::time::date_of(clock.as_of).ok_or_else(|| invalid("as-of out of range"))?;
    let lanes_over = |days: i64, wanted: Option<HashSet<String>>| {
        let read = crate::daily_view::read_daily_panel(
            &roots.canonical,
            MarketId::Kr,
            end - chrono::Duration::days(days),
            end,
            wanted,
            Some(clock.cutoff_ns),
        )?;
        crate::daily_view::view_series(&roots.canonical, MarketId::Kr, &read, clock.cutoff_ns)
    };
    let (lanes, refused) = lanes_over(D3F_LOOKBACK_DAYS, None)?;
    let mut out: BTreeMap<String, Option<f64>> = lanes
        .iter()
        .filter(|(id, _)| sel::is_common(id))
        .map(|(id, s)| (id.clone(), sel::drawdown_at(s, session, sel::DD_SESSIONS)))
        .collect();
    let short: HashSet<String> = lanes
        .iter()
        .filter(|(id, s)| {
            sel::is_common(id) && sel::drawdown_wants_history(s, session, sel::DD_SESSIONS)
        })
        .map(|(id, _)| id.clone())
        .collect();
    drop(lanes);
    let asked = short.len();
    let mut decided = 0;
    if !short.is_empty() {
        let (longer, _) = lanes_over(D3F_HISTORY_DAYS, Some(short))?;
        for (id, s) in &longer {
            if let Some(dd) = sel::drawdown_at(s, session, sel::DD_SESSIONS) {
                out.insert(id.clone(), Some(dd));
                decided += 1;
            }
        }
    }
    let known = out.values().filter(|d| d.is_some()).count();
    report.notes.push(format!(
        "select d3f: {} lanes · dd756 known {known} (second read {asked} lanes, {decided} decided) · view refused {}",
        out.len(),
        refused.len()
    ));
    Ok(out)
}

/// Produces and (unless `dry_run`) commits the sets of `market` at `clock`.
///
/// # Errors
///
/// An unreadable input or a refused commit.
pub fn run(
    market: &str,
    roots: &Roots,
    clock: Clock,
    families: Families,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    dry_run: bool,
) -> Result<Report> {
    let market_id = MarketId::from_code(market).map_err(|e| invalid(e.to_string()))?;
    let mut report = Report::default();
    let mut rows: Vec<OwnedFeature> = Vec::new();
    let mut lineage: Vec<String> = vec![
        format!("rule:{SCREEN_INPUTS_RULE}"),
        stock_symbol::id_scheme_marker("canonical"),
        format!(
            "as-of:{}:cutoff_ns={}",
            date_label(clock.as_of),
            clock.cutoff_ns
        ),
    ];
    if families.fund
        || (families.select && market_id == MarketId::Kr)
        || families.junk
        || families.story
    {
        let periods = read_periods(&roots.analysis, market)?;
        lineage.push(format!(
            "input:analysis/fundamental_periods/market={market}"
        ));
        if families.fund {
            rows.extend(fund_rows(&periods, clock, resolve, &mut report));
        }
        if families.select && market_id == MarketId::Kr {
            lineage.push("input:canonical/bars/market=KR/tf=D1:view".to_string());
            rows.extend(select_rows(roots, &periods, clock, resolve, &mut report)?);
        }
        if families.junk || families.story {
            lineage.push(format!(
                "rule:{} rule:{}",
                crate::junk::JUNK_RULE,
                crate::story_inputs::STORY_RULE
            ));
            let (more, inputs) = junk_story_rows(
                roots,
                market_id,
                clock,
                &periods,
                families,
                None,
                resolve,
                &mut report,
            )?;
            rows.extend(more);
            lineage.extend(inputs);
        }
    }
    if families.flow && market_id == MarketId::Kr {
        let dir = roots.state.join("acc_inputs").join("KR");
        match pick_acc_inputs(&dir, clock.cutoff_ns)? {
            Some((path, produced)) => {
                let bytes = std::fs::read(&path)?;
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                report.notes.push(format!("flows: {name}"));
                lineage.push(format!(
                    "input:state/acc_inputs/KR/{name}:produced_at_ns={produced}"
                ));
                rows.extend(flow_rows(&bytes, clock, resolve, &mut report)?);
            }
            None => report.notes.push(format!(
                "flows: no acc_inputs.v1 document in {} by the cutoff — no rows",
                dir.display()
            )),
        }
    }
    if families.short {
        match market_id {
            MarketId::Kr => {
                let dir = roots.state.join("krx_supply_short").join("short_balance");
                lineage.push("input:state/krx_supply_short/short_balance".to_string());
                rows.extend(kr_short_rows(&dir, clock, resolve, &mut report)?);
                lineage.push(format!("input:features/{SET_KR_LOAN}+{SET_KR_SSTS}"));
                rows.extend(kr_short_proxy_rows(&roots.features, clock, &mut report)?);
            }
            MarketId::Us => {
                lineage.push("input:features/us_shint".to_string());
                rows.extend(us_short_rows(&roots.features, clock, &mut report)?);
            }
        }
    }
    report.writes = commit_features(
        &roots.features,
        rows,
        |row| {
            let set = stock_domain::lake::feature_set_of(&row.feature_id)
                .ok_or_else(|| invalid(format!("{} names no set", row.feature_id)))?;
            Ok(instrument_features_segment(
                market_id,
                set,
                &month_of(row.ts_ns)?,
            ))
        },
        WRITER_ID,
        &lineage,
        dry_run,
    )?;
    Ok(report)
}

/// Why a names-only story run is not committed: no run of the whole market judged its session yet
/// ([`story_rows_for`]).
pub const STORY_FULL_RUN_PENDING: &str = "STORY_FULL_RUN_PENDING";

/// The `scrin_story` rows (with their `scrin_honey` judgement) of the lanes `names` holds alone —
/// the stock grade's input fill ([`crate::grade_inputs`], 정민님 2026-10-28: the names that need a
/// grade, never the universe): every market-wide input (the earnings-yield percentile, the theme
/// ranks, the feeds' coverage) is read over every lane as the whole run reads it, so a name's rows
/// are the ones the whole run would write at this instant. Committed (`dry_run` false) only when a
/// run of the whole market already judged the same session — some instrument outside `names` holds
/// a committed `session` row of it — else [`STORY_FULL_RUN_PENDING`]: the 꿀종목 list reads the
/// newest session a partition judged as the whole run (`stock-host` `surface_http::honey`), and a
/// session first written for a handful of names would shrink it to them. Readers take each
/// instrument's newest run, so the committed rows supersede the names' earlier ones of the session.
///
/// # Errors
///
/// An unreadable input, a refused commit, or [`STORY_FULL_RUN_PENDING`].
pub fn story_rows_for(
    market: &str,
    roots: &Roots,
    clock: Clock,
    names: &BTreeSet<String>,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    dry_run: bool,
) -> Result<(Report, Vec<OwnedFeature>)> {
    let market_id = MarketId::from_code(market).map_err(|e| invalid(e.to_string()))?;
    let mut report = Report::default();
    let periods = read_periods(&roots.analysis, market)?;
    let families = Families {
        fund: false,
        flow: false,
        short: false,
        select: false,
        junk: false,
        story: true,
    };
    let (rows, inputs) = junk_story_rows(
        roots,
        market_id,
        clock,
        &periods,
        families,
        Some(names),
        resolve,
        &mut report,
    )?;
    let mut lineage: Vec<String> = vec![
        format!("rule:{SCREEN_INPUTS_RULE}"),
        stock_symbol::id_scheme_marker("canonical"),
        format!(
            "as-of:{}:cutoff_ns={}",
            date_label(clock.as_of),
            clock.cutoff_ns
        ),
        format!("input:analysis/fundamental_periods/market={market}"),
        format!(
            "rule:{} grade-fill names={}",
            crate::story_inputs::STORY_RULE,
            names.len()
        ),
    ];
    lineage.extend(inputs);
    if dry_run || rows.is_empty() {
        return Ok((report, rows));
    }
    let session_id = format!("{}__session", crate::story_inputs::SET_STORY);
    let session = rows
        .iter()
        .find(|row| row.feature_id == session_id)
        .and_then(|row| row.value_raw);
    let own: BTreeSet<&str> = rows.iter().map(|row| row.instrument_id.as_str()).collect();
    let day_of_key = |key: i64| {
        chrono::NaiveDate::parse_from_str(&key.to_string(), "%Y%m%d")
            .ok()
            .map(date32)
    };
    let judged = match session.and_then(day_of_key) {
        Some(day) => {
            // Rows partition by their run instant's month: from the session through the run's day.
            let batches = read_set_months(
                &roots.features,
                market_id,
                crate::story_inputs::SET_STORY,
                day,
                clock.as_of.max(day),
            )?;
            feature_rows(&batches)
                .map_err(|e| invalid(format!("scrin_story: {e}")))?
                .iter()
                .any(|row| {
                    row.feature_id == session_id
                        && row.value_raw == session
                        && !own.contains(row.instrument_id)
                })
        }
        None => false,
    };
    if !judged {
        return Err(invalid(format!(
            "{STORY_FULL_RUN_PENDING}: no whole-market story run of {market} judged session {} yet",
            session.map_or_else(|| "unknown".to_owned(), |key| key.to_string())
        )));
    }
    report.writes = commit_features(
        &roots.features,
        rows.clone(),
        |row| {
            let set = stock_domain::lake::feature_set_of(&row.feature_id)
                .ok_or_else(|| invalid(format!("{} names no set", row.feature_id)))?;
            Ok(instrument_features_segment(
                market_id,
                set,
                &month_of(row.ts_ns)?,
            ))
        },
        WRITER_ID,
        &lineage,
        false,
    )?;
    Ok((report, rows))
}
