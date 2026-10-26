//! The lake inputs of the `junk` and `story` families of `stock-analysis screen-inputs`
//! ([`crate::junk`], [`crate::story_inputs`]): every reader here turns one source into the plain
//! inputs the kernels judge, keeps only what they read (month by month for the wide sources), and
//! states how far back each feed is complete — the kernels never take an absent row for a zero.
//!
//! | reader | source | kept | coverage |
//! |---|---|---|---|
//! | [`read_daily`] | canonical `bars` D1 on the corporate-action view, [`LONG_READ_DAYS`] (a second read of [`HISTORY_READ_DAYS`] for the lanes short of the drawdown's 756 bars, the `scrin_select` rule) | per lane [`Lane`]: newest close, 756-bar drawdown, 50-bar U/D volume ratio, 20-bar return, 20-bar mean traded value, the price states ([`PriceStates`]) | the market calendar (sessions ≥ 100 lanes hold a bar) |
//! | [`read_kr_events`] | canonical `events` `source=dart_ds005` (DS005 major reports) | per instrument the decisions with their receipt day, kind, title, purpose | the eight corporate-action kinds from the backfill's first row, the other kinds from the daily ingest's first row (the earliest receipt of a kind outside the eight) |
//! | [`read_dart`] | analysis `dart_filings.v1` | per ticker the titles the rules classify | back from the session to the first weekday without a complete read of every class |
//! | [`read_kr_status`] | features `kr_status` (KIS designation flags) | per instrument the days a 관리 · 투자위험 · 투자경고 designation was observed | from the earliest observation in the market |
//! | [`share_action_days`] | canonical `corporate_actions` | per instrument the first sessions of a split, consolidation, bonus issue, reduction, merger or spin-off | — |
//! | [`read_reference`] | analysis `instrument_reference` (KR `krx_openapi_daily`, US `sec_facts_compact` · `nasdaq_symbol_directory`) | listed shares around the window's start and end, names | from the earliest committed month |
//! | [`read_news`] | analysis `company_news.v1` | per ticker the complete reads and the items' publication days | the reads themselves ([`crate::story_inputs::news_coverage`]) |
//! | [`read_surprises`] | analysis `consensus.v1` `SURPRISE` (US) | per ticker the EPS rows | — |
//! | [`read_flows`] | canonical `investor_flows.v1` (`FlowReadMode::Live`) | per ticker the foreign + institution net of each session | the window's sessions the flows cover |
//!
//! Point in time: a row is read when it was received by the run's cutoff and describes a day on
//! or before the as-of date (a DART receipt day counts from the next session, as everywhere).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use arrow::array::{Date32Array, Int64Array, StringArray, UInt32Array};
use chrono::{Datelike, NaiveDate, Weekday};
use serde_json::Value;
use stock_domain::canonical::CorporateActionKind;
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{FEATURES_DATASET, instrument_features_segment};
use stock_domain::market::MarketId;
use stock_lake::investor_flows::{FlowCell, FlowReadMode, read_window};
use stock_strategy::disclosure::classify;

use crate::consensus::{ConsensusRow, Kind};
use crate::daily_view::{ViewSeries, read_daily_panel, view_series};
use crate::error::{Result, invalid};
use crate::feature_commit::month_of;
use crate::ingest::read_committed;
use crate::junk::{Cause as JunkCause, Drawdown, Shares};
use crate::screen_inputs::{Clock, D3F_HISTORY_DAYS, D3F_LOOKBACK_DAYS};
use crate::selection::{DD_SESSIONS, calendar, drawdown_at, drawdown_wants_history};
use crate::staging::ReferenceRow;
use crate::story_inputs::{
    Cause as StoryCause, FLOW_LONG, Reading, THEME_RETURN_SESSIONS, UD_BARS, ud_ratio,
};
use crate::table::{column, opt_date, opt_str};
use crate::time::{date_of, date32, day_start_ns, market_tz, month_label, session_date};

/// Calendar days of D1 the families read behind the as-of date (the D3 filter's first read).
pub const LONG_READ_DAYS: i64 = D3F_LOOKBACK_DAYS;
/// Calendar days of the second read, of the lanes short of the drawdown's bars only.
pub const HISTORY_READ_DAYS: i64 = D3F_HISTORY_DAYS;
/// Sessions of the 20-bar mean traded value.
pub const ADV_SESSIONS: usize = 20;
/// Of them, the sessions with a stated traded value the mean needs [U].
pub const ADV_MIN_KNOWN: usize = 15;
/// The DS005 kinds the corporate-action backfill fetched from 2015 (`stockbot_io.providers.kr.
/// dart_major_reports.CORPORATE_ACTION_ENDPOINTS`); every other kind comes from the daily ingest.
pub const CA_ENDPOINTS: [&str; 8] = [
    "piicDecsn",
    "fricDecsn",
    "pifricDecsn",
    "crDecsn",
    "cmpMgDecsn",
    "cmpDvDecsn",
    "cmpDvmgDecsn",
    "stkExtrDecsn",
];
/// The `events` dataset below the canonical lake root.
const EVENTS_DATASET: &str = "events";
/// The DS005 source family.
pub const DS005_SOURCE: &str = "dart_ds005";
/// A DART title's correction tags: a correction restates an earlier filing and is not another.
pub const CORRECTION_TAGS: [&str; 3] = ["[기재정정]", "[첨부정정]", "[첨부추가]"];

/// A market's consensus rows by ticker and the first receipt (UTC ns) of one ([`read_consensus`]).
pub type ConsensusBook = (HashMap<String, Vec<ConsensusRow>>, Option<i64>);
/// US dei share counts by ticker: `(the count's day, its filing day, shares)` ([`read_dei`]).
pub type DeiCounts = HashMap<String, Vec<(i32, i32, f64)>>;
/// US Form 4 trades by ticker: `(transaction day, signed shares)` ([`read_form4`]).
pub type Form4Trades = HashMap<String, Vec<(i32, f64)>>;
/// KR foreign + institution nets by ticker, one per session ([`read_flows`]).
pub type FlowNets = HashMap<String, Vec<Reading<f64>>>;

/// `YYYYMMDD` of a `Date32`.
pub fn yyyymmdd(day: i32) -> Option<i64> {
    let d = date_of(day)?;
    Some(i64::from(d.year()) * 10_000 + i64::from(d.month()) * 100 + i64::from(d.day()))
}

// ── D1 ──────────────────────────────────────────────────────────────────────

/// What the families read of one D1 lane at the session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lane {
    /// The newest bar on or before the session: `(day, close)`.
    pub last: Option<(i32, f64)>,
    /// The 756-bar drawdown at the session (`selection::drawdown_at`).
    pub drawdown: Drawdown,
    /// The up/down volume ratio of the last 50 bars.
    pub ud50: Reading<f64>,
    /// `close / close 20 bars before − 1` at the session, no cut inside.
    pub ret20: Option<f64>,
    /// The mean stated traded value of the last 20 bars (market currency).
    pub adv20: Option<f64>,
    /// The price states the company grade's tags read ([`PriceStates`], `crate::honey`).
    pub price: Reading<PriceStates>,
}

/// Bars the price states read: the 52-week high close (the SMA200 and SMA50 inside it).
pub const PRICE_BARS: usize = 252;

/// Where the close stands at the session over the last [`PRICE_BARS`] closes (`crate::honey`
/// tags; the S2 measurement's `F01` · `F03` · `F05`, `scripts/research/s1_selection.py`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PriceStates {
    /// `(close ÷ SMA200 − 1) × 100`.
    pub ext200_pct: f64,
    /// `(close ÷ the highest close of the last 252 bars − 1) × 100`.
    pub off_high_pct: f64,
    /// `close > SMA200 ∧ SMA50 > SMA200`.
    pub trend_up: bool,
}

/// The price states of `closes` (the last [`PRICE_BARS`], oldest first); a close not positive
/// or not finite is `INPUT_MISSING`.
pub fn price_states(closes: &[f64]) -> Reading<PriceStates> {
    if closes.len() < PRICE_BARS || closes.iter().any(|c| !c.is_finite() || *c <= 0.0) {
        return Err(StoryCause::InputMissing);
    }
    let last = &closes[closes.len() - PRICE_BARS..];
    let mean = |n: usize| last[PRICE_BARS - n..].iter().sum::<f64>() / n as f64;
    let (close, sma200, sma50) = (last[PRICE_BARS - 1], mean(200), mean(50));
    let high = last.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Ok(PriceStates {
        ext200_pct: (close / sma200 - 1.0) * 100.0,
        off_high_pct: (close / high - 1.0) * 100.0,
        trend_up: close > sma200 && sma50 > sma200,
    })
}

/// Whether a session in `s.days[from..=to]` follows a cut (a price break the view did not adjust).
fn cut_inside(s: &ViewSeries, from: usize, to: usize) -> bool {
    s.days[from..=to].iter().any(|d| s.cuts.contains(d))
}

fn drawdown_of(s: &ViewSeries, session: NaiveDate) -> Drawdown {
    if let Some(dd) = drawdown_at(s, session, DD_SESSIONS) {
        return Drawdown::Known(dd);
    }
    let Ok(k) = s.days.binary_search(&session) else {
        return Drawdown::Unjudged(JunkCause::NoBar);
    };
    if k + 1 < DD_SESSIONS {
        if k >= 1 && cut_inside(s, 1, k) {
            Drawdown::Unjudged(JunkCause::SeriesCut)
        } else {
            Drawdown::Unjudged(JunkCause::D1HistoryShort)
        }
    } else if cut_inside(s, k + 2 - DD_SESSIONS, k) {
        Drawdown::Unjudged(JunkCause::SeriesCut)
    } else {
        Drawdown::Unjudged(JunkCause::InputMissing)
    }
}

/// The families' reading of one lane at `session` ([`Lane`]).
pub fn lane_facts(s: &ViewSeries, session: NaiveDate) -> Lane {
    let last = s
        .days
        .iter()
        .rposition(|d| *d <= session)
        .map(|k| (date32(s.days[k]), s.close[k]));
    let at = s.days.binary_search(&session).ok();
    let ud50 = match at {
        None => Err(StoryCause::NoBar),
        Some(k) if k < UD_BARS => Err(StoryCause::D1HistoryShort),
        Some(k) if cut_inside(s, k + 1 - UD_BARS, k) => Err(StoryCause::SeriesCut),
        Some(k) => ud_ratio(&s.close[k - UD_BARS..=k], &s.volume[k - UD_BARS..=k]),
    };
    let n = THEME_RETURN_SESSIONS;
    let ret20 = at
        .filter(|k| *k >= n && !cut_inside(s, k + 1 - n, *k))
        .and_then(|k| (s.close[k - n] > 0.0).then(|| s.close[k] / s.close[k - n] - 1.0))
        .filter(|r| r.is_finite());
    let adv20 = at.filter(|k| *k >= ADV_SESSIONS - 1).and_then(|k| {
        let known: Vec<f64> = s.turnover[k + 1 - ADV_SESSIONS..=k]
            .iter()
            .copied()
            .flatten()
            .filter(|v| v.is_finite())
            .collect();
        (known.len() >= ADV_MIN_KNOWN).then(|| known.iter().sum::<f64>() / known.len() as f64)
    });
    let price = match at {
        None => Err(StoryCause::NoBar),
        Some(k) if k + 1 < PRICE_BARS => Err(StoryCause::D1HistoryShort),
        Some(k) if cut_inside(s, k + 2 - PRICE_BARS, k) => Err(StoryCause::SeriesCut),
        Some(k) => price_states(&s.close[k + 1 - PRICE_BARS..=k]),
    };
    Lane {
        last,
        drawdown: drawdown_of(s, session),
        ud50,
        ret20,
        adv20,
        price,
    }
}

/// The D1 reading of one market.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Daily {
    /// The market session judged: the last calendar session on or before the as-of date.
    pub session: i32,
    /// The calendar's sessions up to it, ascending (`Date32`).
    pub sessions: Vec<i32>,
    /// Lane (ticker) → its reading.
    pub lanes: BTreeMap<String, Lane>,
    /// Lanes the view refused.
    pub refused: usize,
    /// Lanes read again for the drawdown, and of them decided.
    pub second_read: (usize, usize),
}

/// Every lane of `market` at the last market session on or before the as-of date (module doc);
/// `None` when the read holds no session.
///
/// # Errors
///
/// An unreadable `D1` partition or corporate-action basis.
pub fn read_daily(canonical: &Path, market: MarketId, clock: Clock) -> Result<Option<Daily>> {
    let end = date_of(clock.as_of).ok_or_else(|| invalid("as-of out of range"))?;
    let lanes_over = |days: i64, wanted: Option<HashSet<String>>| {
        let read = read_daily_panel(
            canonical,
            market,
            end - chrono::Duration::days(days),
            end,
            wanted,
            Some(clock.cutoff_ns),
        )?;
        view_series(canonical, market, &read, clock.cutoff_ns)
    };
    let (lanes, refused) = lanes_over(LONG_READ_DAYS, None)?;
    let cal = calendar(&lanes);
    let Some(i) = cal.iter().rposition(|d| *d <= end) else {
        return Ok(None);
    };
    let session = cal[i];
    let mut out: BTreeMap<String, Lane> = BTreeMap::new();
    let mut short: HashSet<String> = HashSet::new();
    for (id, s) in &lanes {
        if drawdown_wants_history(s, session, DD_SESSIONS) {
            short.insert(id.clone());
        }
        out.insert(id.clone(), lane_facts(s, session));
    }
    drop(lanes);
    let asked = short.len();
    let mut decided = 0;
    if !short.is_empty() {
        let (longer, _) = lanes_over(HISTORY_READ_DAYS, Some(short))?;
        for (id, s) in &longer {
            if let (Some(dd), Some(lane)) = (drawdown_at(s, session, DD_SESSIONS), out.get_mut(id))
            {
                lane.drawdown = Drawdown::Known(dd);
                decided += 1;
            }
        }
    }
    Ok(Some(Daily {
        session: date32(session),
        sessions: cal[..=i].iter().copied().map(date32).collect(),
        lanes: out,
        refused: refused.len(),
        second_read: (asked, decided),
    }))
}

// ── KR filings: DS005 and the DART list ─────────────────────────────────────

/// One KR filing as the rules read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KrFiling {
    /// DART receipt number.
    pub receipt: String,
    /// Receipt day (`Date32`).
    pub day: i32,
    /// The DS005 endpoint (`piicDecsn` …), `DART` for a list title.
    pub endpoint: String,
    /// The title as DART lists it.
    pub title: String,
    /// A treasury acquisition's stated purpose (`aq_pp`), when its detail came.
    pub purpose: Option<String>,
}

impl KrFiling {
    /// Its `stock_strategy::disclosure::classify` severity (a reversal title: 0).
    pub fn severity(&self) -> i16 {
        classify(&self.title).severity
    }
}

/// Whether a DART title is a correction of an earlier filing ([`CORRECTION_TAGS`]).
pub fn is_correction(title: &str) -> bool {
    let t = title.trim_start();
    CORRECTION_TAGS.iter().any(|tag| t.starts_with(tag))
}

/// The DS005 decisions of the market.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KrEvents {
    /// Symbol-master id → its decisions (corrections left out, each receipt once).
    pub by_id: HashMap<String, Vec<KrFiling>>,
    /// The first receipt day of a corporate-action kind ([`CA_ENDPOINTS`]) in the read.
    pub since_ca: Option<i32>,
    /// The first receipt day of any other kind (the daily ingest's start).
    pub since_all: Option<i32>,
    /// Rows read.
    pub rows: usize,
}

impl KrEvents {
    /// How far back the feed of `endpoint` is complete (module doc).
    pub fn since(&self, endpoint: &str) -> Option<i32> {
        if CA_ENDPOINTS.contains(&endpoint) {
            self.since_ca
        } else {
            self.since_all
        }
    }

    /// The decisions of `id` whose endpoint is one of `endpoints`.
    pub fn of<'a>(&'a self, id: &str, endpoints: &'a [&str]) -> impl Iterator<Item = &'a KrFiling> {
        self.by_id
            .get(id)
            .into_iter()
            .flatten()
            .filter(move |f| endpoints.contains(&f.endpoint.as_str()))
    }
}

/// The DS005 decisions received from `from_day` through the as-of date (and the year before
/// `from_day`, for the feeds' first days), by the cutoff.
///
/// # Errors
///
/// An unreadable partition or a payload that is not JSON.
pub fn read_kr_events(canonical: &Path, clock: Clock, from_day: i32) -> Result<KrEvents> {
    let year_of = |day: i32| date_of(day).map_or(1970, |d| d.year());
    let mut out = KrEvents::default();
    // source_event_id → (revision, instrument, filing, correction)
    let mut held: HashMap<String, (u32, String, KrFiling, bool)> = HashMap::new();
    for year in (year_of(from_day) - 1)..=(year_of(clock.as_of) + 1) {
        let partition = format!("market=KR/source={DS005_SOURCE}/period={year:04}");
        let Some((_, batches)) = read_committed(canonical, EVENTS_DATASET, &partition)? else {
            continue;
        };
        for batch in &batches {
            let instruments = column::<StringArray>(batch, "instrument_id")?;
            let ids = column::<StringArray>(batch, "source_event_id")?;
            let kinds = column::<StringArray>(batch, "source_event_kind")?;
            let days = column::<Date32Array>(batch, "available_date")?;
            let ingested = column::<Int64Array>(batch, "ingested_at_ns")?;
            let revisions = column::<UInt32Array>(batch, "revision")?;
            let payloads = column::<StringArray>(batch, "payload_json")?;
            for i in 0..batch.num_rows() {
                let (Some(instrument), Some(kind), Some(day)) = (
                    opt_str(instruments, i),
                    opt_str(kinds, i),
                    opt_date(days, i),
                ) else {
                    continue;
                };
                if day > clock.as_of || ingested.value(i) > clock.cutoff_ns {
                    continue;
                }
                let Some(endpoint) = kind.strip_prefix("DS005:") else {
                    continue;
                };
                out.rows += 1;
                let slot = if CA_ENDPOINTS.contains(&endpoint) {
                    &mut out.since_ca
                } else {
                    &mut out.since_all
                };
                if slot.is_none_or(|first| day < first) {
                    *slot = Some(day);
                }
                let revision = revisions.value(i);
                let id = ids.value(i);
                if held.get(id).is_some_and(|(r, ..)| *r >= revision) {
                    continue;
                }
                let payload: Value = serde_json::from_str(payloads.value(i))
                    .map_err(|e| invalid(format!("{EVENTS_DATASET}/{partition}: payload: {e}")))?;
                let title = payload["report"]["report_nm"]
                    .as_str()
                    .or_else(|| payload["type_ko"].as_str())
                    .unwrap_or_default()
                    .to_string();
                let correction =
                    payload["correction"].as_bool().unwrap_or(false) || is_correction(&title);
                let purpose = payload["detail"]
                    .as_array()
                    .and_then(|rows| rows.first())
                    .and_then(|row| row["aq_pp"].as_str())
                    .map(str::to_string);
                held.insert(
                    id.to_string(),
                    (
                        revision,
                        instrument.to_string(),
                        KrFiling {
                            receipt: id.to_string(),
                            day,
                            endpoint: endpoint.to_string(),
                            title,
                            purpose,
                        },
                        correction,
                    ),
                );
            }
        }
    }
    for (_, instrument, filing, correction) in held.into_values() {
        if !correction {
            out.by_id.entry(instrument).or_default().push(filing);
        }
    }
    Ok(out)
}

/// The DART list titles the rules read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DartTitles {
    /// Ticker (`stock_code`) → its kept filings (corrections left out).
    pub by_ticker: HashMap<String, Vec<KrFiling>>,
    /// The list is complete from this day through the day before the as-of date (module doc).
    pub since: Option<i32>,
    /// Months that held a committed partition.
    pub months_read: usize,
}

/// Whether a list title is read by a rule (a designation, a largest-holder change, or any
/// classified severity).
pub fn title_kept(title: &str) -> bool {
    designation_title(title) || control_change_title(title) || classify(title).severity != 0
}

/// J4's KR designation titles (관리종목 · 투자경고 · 투자위험 · 불성실공시법인 지정 — not a release,
/// not a notice of intent).
pub fn designation_title(title: &str) -> bool {
    let compact: String = title.chars().filter(|c| !c.is_whitespace()).collect();
    [
        "관리종목지정",
        "투자경고종목지정",
        "투자위험종목지정",
        "불성실공시법인지정",
    ]
    .iter()
    .any(|k| compact.contains(k))
        && !["해제", "취소", "예고"].iter().any(|k| compact.contains(k))
}

/// J6's KR largest-holder change titles. A change is often filed twice — the contract or pledge
/// that leads to it (`최대주주변경을수반하는주식양수도계약체결`, `…주식담보제공계약체결`) and the change
/// itself (`최대주주변경`) — so the keyword rule counts a title naming `최대주주변경` only when it names
/// none of `수반` · `계약` · `담보`: one event, one filing.
pub fn control_change_title(title: &str) -> bool {
    let compact: String = title.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("최대주주변경")
        && !["수반", "계약", "담보"].iter().any(|k| compact.contains(k))
}

/// The DART list from `from_day` through the as-of date (`None` when no month holds a committed
/// partition — the source is not collected).
///
/// # Errors
///
/// An unreadable partition.
pub fn read_dart(analysis: &Path, clock: Clock, from_day: i32) -> Result<Option<DartTitles>> {
    let (Some(from), Some(to)) = (date_of(from_day - 7), date_of(clock.as_of)) else {
        return Err(invalid("dart_filings: window out of range"));
    };
    let mut out = DartTitles::default();
    let mut classes: BTreeMap<i32, BTreeSet<String>> = BTreeMap::new();
    for month in crate::dart_filings::months(from, to) {
        let rows = crate::dart_filings::read_month(analysis, &month)?;
        if rows.is_empty() {
            continue;
        }
        out.months_read += 1;
        for row in rows {
            if row.available_at_ns > clock.cutoff_ns || row.rcept_dt > clock.as_of {
                continue;
            }
            if row.is_read() {
                if row.is_complete() {
                    classes
                        .entry(row.rcept_dt)
                        .or_default()
                        .insert(row.corp_cls);
                }
                continue;
            }
            let (Some(ticker), Some(title), Some(receipt)) =
                (row.stock_code, row.report_nm, row.rcept_no)
            else {
                continue;
            };
            if is_correction(&title) || !title_kept(&title) {
                continue;
            }
            out.by_ticker.entry(ticker).or_default().push(KrFiling {
                receipt,
                day: row.rcept_dt,
                endpoint: "DART".to_string(),
                title,
                purpose: None,
            });
        }
    }
    if out.months_read == 0 {
        return Ok(None);
    }
    let complete: BTreeSet<i32> = classes
        .into_iter()
        .filter(|(_, c)| c.len() == crate::dart_filings::CLASSES.len())
        .map(|(day, _)| day)
        .collect();
    // Back from the day before the as-of date: every weekday complete.
    let floor = from_day - 7;
    let mut since = None;
    let mut day = clock.as_of - 1;
    while day >= floor {
        let weekday = date_of(day).map(|d| d.weekday());
        let required = !matches!(weekday, Some(Weekday::Sat | Weekday::Sun));
        if required && !complete.contains(&day) {
            break;
        }
        since = Some(day);
        day -= 1;
    }
    out.since = since;
    Ok(Some(out))
}

// ── kr_status history ───────────────────────────────────────────────────────

/// The KR designation history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusHistory {
    /// Symbol-master id → the days a 관리 · 투자위험 · 투자경고 designation was observed.
    pub designated: HashMap<String, Vec<i32>>,
    /// The earliest day any instrument was observed (the feed's start).
    pub since: Option<i32>,
}

/// The UTC month labels of the feature partitions covering `[from_day, to_day]` (market days).
fn feature_months(market: MarketId, from_day: i32, to_day: i32) -> Result<BTreeSet<String>> {
    let tz = market_tz(market.code())?;
    let mut months = BTreeSet::new();
    for day in from_day..=to_day + 1 {
        if let Some(ns) = day_start_ns(tz, day) {
            months.insert(month_of(ns)?);
        }
    }
    Ok(months)
}

/// The `kr_status` observations from `from_day` through the as-of date.
///
/// # Errors
///
/// An unreadable partition.
pub fn read_kr_status(features: &Path, clock: Clock, from_day: i32) -> Result<StatusHistory> {
    use stock_data::kr_status::{Block, Designation, REQUIRED_FIELDS, classify_features};
    let tz = market_tz("KR")?;
    let mut out = StatusHistory::default();
    for month in feature_months(MarketId::Kr, from_day, clock.as_of)? {
        let partition = instrument_features_segment(MarketId::Kr, "kr_status", &month);
        let Some((_, batches)) = read_committed(features, FEATURES_DATASET, &partition)? else {
            continue;
        };
        let rows = feature_rows(&batches).map_err(|e| invalid(format!("kr_status: {e}")))?;
        // (instrument, ts) → the five fields.
        let mut answers: BTreeMap<(&str, i64), [Option<f64>; 5]> = BTreeMap::new();
        for row in &rows {
            if row.available_at_ns > clock.cutoff_ns || row.ts_ns > clock.cutoff_ns {
                continue;
            }
            let Some(field) = row.feature_id.strip_prefix("kr_status__") else {
                continue;
            };
            let Some(at) = REQUIRED_FIELDS.iter().position(|f| *f == field) else {
                continue;
            };
            let value = match row.quality {
                "MISSING" | "UNSUPPORTED" => None,
                _ => row.value.or_else(|| {
                    row.value_raw.map(|raw| {
                        raw as f64 / 10_f64.powi(i32::from(row.value_scale.unwrap_or(0)))
                    })
                }),
            };
            answers.entry((row.instrument_id, row.ts_ns)).or_default()[at] = value;
        }
        for ((instrument, ts), values) in answers {
            let Some(day) = session_date(tz, ts).map(date32) else {
                continue;
            };
            if !(from_day..=clock.as_of).contains(&day) {
                continue;
            }
            if out.since.is_none_or(|first| day < first) {
                out.since = Some(day);
            }
            if let Designation::Blocked { blocks, .. } = classify_features(values)
                && blocks.iter().any(|b| {
                    matches!(
                        b,
                        Block::Management | Block::InvestRisk | Block::InvestWarning
                    )
                })
            {
                out.designated
                    .entry(instrument.to_string())
                    .or_default()
                    .push(day);
            }
        }
    }
    Ok(out)
}

// ── corporate actions · reference ───────────────────────────────────────────

/// Symbol-master id → the first sessions on the new count of every action that changes the share
/// count without a holder's new money (split, consolidation, bonus issue, reduction, merger,
/// spin-off) knowable by the cutoff.
///
/// # Errors
///
/// An unreadable or unverified `corporate_actions` partition.
pub fn share_action_days(
    canonical: &Path,
    market: MarketId,
    cutoff_ns: i64,
) -> Result<HashMap<String, Vec<i32>>> {
    let mut out: HashMap<String, Vec<i32>> = HashMap::new();
    for action in crate::price_basis::read_corporate_actions(canonical, market)? {
        if crate::price_basis::knowable_from(&action, market) > cutoff_ns {
            continue;
        }
        let counts = matches!(
            action.kind,
            CorporateActionKind::Split
                | CorporateActionKind::ReverseSplit
                | CorporateActionKind::BonusIssue
                | CorporateActionKind::CapitalReduction
                | CorporateActionKind::Merger
                | CorporateActionKind::Spinoff
        );
        if let (true, Some(day)) = (counts, action.ex_date.or(action.record_date)) {
            out.entry(action.instrument_id.clone())
                .or_default()
                .push(day);
        }
    }
    Ok(out)
}

/// The `instrument_reference` facts the families read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reference {
    /// Ticker → `(as-of day, listed shares)`, ascending.
    pub shares: HashMap<String, Vec<(i32, f64)>>,
    /// Ticker → its name (the newest observation).
    pub names: HashMap<String, String>,
    /// The earliest committed month of the market (`YYYY-MM`).
    pub first_month: Option<String>,
}

/// The share-count source of `market` (the outstanding count, not a weighted average).
pub fn shares_source(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "krx_openapi_daily",
        MarketId::Us => "sec_facts_compact",
    }
}

/// The name sources of `market` (US: the listing master's rows, whichever master was staged —
/// [`crate::compute::US_MASTER_SOURCES`], T4.12).
pub fn name_sources(market: MarketId) -> &'static [&'static str] {
    match market {
        MarketId::Kr => &["krx_openapi_daily"],
        MarketId::Us => crate::compute::US_MASTER_SOURCES,
    }
}

/// The months around `start_day` and the as-of date (each with the month before).
fn reference_read_months(start_day: i32, as_of: i32) -> BTreeSet<String> {
    [start_day - 31, start_day, as_of - 31, as_of]
        .into_iter()
        .map(month_label)
        .collect()
}

/// The reference facts around the share window `[start_day, as_of]`.
///
/// # Errors
///
/// An unreadable partition.
pub fn read_reference(
    analysis: &Path,
    market: MarketId,
    clock: Clock,
    start_day: i32,
) -> Result<Reference> {
    use stock_lake::analysis_schema::INSTRUMENT_REFERENCE_DATASET;
    let mut out = Reference::default();
    let dir = analysis
        .join(INSTRUMENT_REFERENCE_DATASET)
        .join(format!("market={}", market.code()));
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(month) = name.strip_prefix("period=")
                && stock_lake::layout::read_current(&entry.path())
                    .ok()
                    .flatten()
                    .is_some()
                && out.first_month.as_deref().is_none_or(|first| month < first)
            {
                out.first_month = Some(month.to_string());
            }
        }
    }
    let months: Vec<String> = reference_read_months(start_day, clock.as_of)
        .into_iter()
        .collect();
    let rows: Vec<ReferenceRow> =
        crate::compute::read_references(analysis, market.code(), &months)?;
    let mut named: HashMap<String, i32> = HashMap::new();
    for row in rows {
        if row.as_of_date > clock.as_of || row.ingested_at_ns > clock.cutoff_ns {
            continue;
        }
        if row.source_id == shares_source(market)
            && let Some(shares) = row
                .number("listed_shares")
                .filter(|v| v.is_finite() && *v > 0.0)
        {
            out.shares
                .entry(row.instrument_id.clone())
                .or_default()
                .push((row.as_of_date, shares));
        }
        if name_sources(market).contains(&row.source_id.as_str())
            && let Some(name) = row.text("name")
            && named
                .get(&row.instrument_id)
                .is_none_or(|d| row.as_of_date >= *d)
        {
            named.insert(row.instrument_id.clone(), row.as_of_date);
            out.names
                .insert(row.instrument_id.clone(), name.to_string());
        }
    }
    for list in out.shares.values_mut() {
        list.sort_by_key(|a| a.0);
    }
    Ok(out)
}

impl Reference {
    /// The share count of `ticker` at `start_day` and at `as_of` ([`Shares`]).
    pub fn shares_change(&self, ticker: &str, start_day: i32, as_of: i32) -> Shares {
        let Some(first) = self.first_month.as_deref() else {
            return Shares::Unjudged(JunkCause::SourceNotActive);
        };
        if month_label(start_day).as_str() < first {
            return Shares::Unjudged(JunkCause::SharesWindowShort);
        }
        let list = self
            .shares
            .get(ticker)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let latest = |limit: i32| list.iter().rev().find(|(d, _)| *d <= limit).copied();
        match (latest(start_day), latest(as_of)) {
            (Some(start), Some(end)) if end.0 > start.0 => Shares::Change { start, end },
            (None, Some(_)) => Shares::Unjudged(JunkCause::SharesStartMissing),
            _ => Shares::Unjudged(JunkCause::InputMissing),
        }
    }
}

// ── news · consensus · flows ────────────────────────────────────────────────

/// One ticker's news as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickerNews {
    /// `(read day, the earliest publication day it asked)` of each complete read.
    pub reads: Vec<(i32, Option<i32>)>,
    /// The items' local publication days.
    pub published: Vec<i32>,
    /// The items' headline tones ([`crate::news_tone`], the market's language), one per
    /// [`TickerNews::published`] entry.
    pub tones: Vec<crate::news_tone::Tone>,
}

impl TickerNews {
    /// `(publication day, tone)` of each item.
    pub fn toned(&self) -> Vec<(i32, crate::news_tone::Tone)> {
        self.published
            .iter()
            .copied()
            .zip(self.tones.iter().copied())
            .collect()
    }

    /// Adds what one row says ([`news_entry`]).
    pub fn push(&mut self, entry: NewsEntry) {
        match entry {
            NewsEntry::Read { day, from } => self.reads.push((day, from)),
            NewsEntry::Item { day, tone } => {
                self.published.push(day);
                self.tones.push(tone);
            }
        }
    }
}

/// What one `company_news.v1` row adds to its ticker's news ([`news_entry`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewsEntry {
    /// A complete read (`OK` · `EMPTY`).
    Read {
        /// The read day.
        day: i32,
        /// The earliest publication day it asked.
        from: Option<i32>,
    },
    /// An item published by the cutoff.
    Item {
        /// Its local publication day.
        day: i32,
        /// Its headline's tone.
        tone: crate::news_tone::Tone,
    },
}

/// What `row` adds at `cutoff_ns` — the screen's and the company analysis's one rule: a row
/// received by the cutoff; a read when complete (`OK` · `EMPTY`), an item when published by the
/// cutoff (its `tz` day, its headline read in `lang`) and, under `relevance` (KR), about the
/// company its search asked ([`crate::news_relevance`]); nothing else.
pub fn news_entry(
    row: &crate::company_news::NewsRow,
    tz: chrono_tz::Tz,
    lang: crate::news_tone::Lang,
    cutoff_ns: i64,
    relevance: Option<&mut crate::news_relevance::Relevance<'_>>,
) -> Option<NewsEntry> {
    if row.available_at_ns > cutoff_ns {
        return None;
    }
    if row.is_read() {
        let complete = matches!(
            row.status.as_deref(),
            Some(crate::company_news::OK | crate::company_news::EMPTY)
        );
        let day = row
            .item_key
            .strip_prefix("read|")
            .and_then(|d| crate::time::parse_date(d).ok())?;
        return complete.then_some(NewsEntry::Read {
            day,
            from: row.window_from,
        });
    }
    let day = row
        .published_at_ns
        .filter(|ns| *ns <= cutoff_ns)
        .and_then(|ns| session_date(tz, ns))
        .map(date32)?;
    if relevance.is_some_and(|rule| !rule.kept(row)) {
        return None;
    }
    Some(NewsEntry::Item {
        day,
        tone: crate::news_tone::tone(lang, row.headline.as_deref().unwrap_or_default()),
    })
}

/// The news of a market.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewsBook {
    /// Ticker → its news.
    pub by_ticker: HashMap<String, TickerNews>,
    /// Rows read (`0` = the source is not collected).
    pub rows: usize,
}

/// The `company_news.v1` rows of `market` covering the news window at the as-of date — KR items
/// only when about the company searched, by the listed `names` ([`crate::news_relevance`]).
///
/// # Errors
///
/// An unreadable partition.
pub fn read_news(
    analysis: &Path,
    market: MarketId,
    clock: Clock,
    names: &crate::news_relevance::ListedNames,
) -> Result<NewsBook> {
    use crate::story_inputs::{NEWS_BASE_DAYS, NEWS_MAX_GAP_DAYS, NEWS_RECENT_DAYS};
    let tz = market_tz(market.code())?;
    let lang = crate::news_tone::Lang::of_market(market.code())
        .ok_or_else(|| invalid(format!("no news language for market {}", market.code())))?;
    let from = clock.as_of - NEWS_RECENT_DAYS - NEWS_BASE_DAYS - NEWS_MAX_GAP_DAYS - 2;
    let mut out = NewsBook::default();
    let mut months: BTreeSet<String> = BTreeSet::new();
    for day in from..=clock.as_of + 1 {
        if let Some(ns) = day_start_ns(tz, day) {
            months.insert(month_of(ns)?);
        }
    }
    let mut relevance =
        (market == MarketId::Kr).then(|| crate::news_relevance::Relevance::new(names));
    for month in months {
        for row in crate::company_news::read_market_month(analysis, market.code(), &month)? {
            out.rows += 1;
            if let Some(entry) = news_entry(&row, tz, lang, clock.cutoff_ns, relevance.as_mut()) {
                out.by_ticker.entry(row.ticker).or_default().push(entry);
            }
        }
    }
    Ok(out)
}

/// The `consensus.v1` rows of `market` that `keep` admits, by ticker, and the first receipt (UTC
/// ns) of a kept row; `None` when no bucket of the market is committed (the source is not
/// collected).
///
/// # Errors
///
/// An unreadable bucket.
pub fn read_consensus(
    analysis: &Path,
    market: MarketId,
    keep: &dyn Fn(&ConsensusRow) -> bool,
) -> Result<Option<ConsensusBook>> {
    use stock_lake::analysis_schema::CONSENSUS_DATASET;
    let mut out: HashMap<String, Vec<ConsensusRow>> = HashMap::new();
    let mut first: Option<i64> = None;
    let mut any = false;
    for bucket in 0..crate::statements::BUCKETS {
        let partition = crate::statements::partition(market.code(), bucket);
        let Some((_, batches)) = read_committed(analysis, CONSENSUS_DATASET, &partition)? else {
            continue;
        };
        any = true;
        for batch in &batches {
            for row in crate::consensus::rows_of(batch)? {
                if keep(&row) {
                    first = Some(first.map_or(row.available_at_ns, |f| f.min(row.available_at_ns)));
                    out.entry(row.instrument_id.clone()).or_default().push(row);
                }
            }
        }
    }
    Ok(any.then_some((out, first)))
}

/// The US consensus surprises (`SURPRISE` EPS rows, Finnhub).
pub fn is_surprise(row: &ConsensusRow) -> bool {
    row.kind == Kind::Surprise && row.metric == "eps"
}

/// The KR house estimates of EPS (`ESTIMATE`, `kis_estimate_perform`).
pub fn is_kr_estimate(row: &ConsensusRow) -> bool {
    row.kind == Kind::Estimate
        && row.metric == "eps"
        && row.source_id == crate::consensus::kis_estimates::SOURCE
}

/// The KR foreign + institution net KRW of each of `sessions` (`Date32`, ascending) per ticker, as
/// a live host reads them at the cutoff (`stock_lake::investor_flows`): a session the flows do not
/// cover, or a ticker's cell not ingested, is its cause — never 0; a ticker that did not trade is 0.
/// `None` when no month partition of the window is committed (the source is not collected).
///
/// # Errors
///
/// The window cannot be read.
pub fn read_flows(canonical: &Path, sessions: &[i32], cutoff_ns: i64) -> Result<Option<FlowNets>> {
    let days: Vec<NaiveDate> = sessions.iter().filter_map(|d| date_of(*d)).collect();
    let window = read_window(canonical, None, &days, cutoff_ns, FlowReadMode::Live)
        .map_err(|e| invalid(format!("investor_flows: {e}")))?;
    if window.partitions.is_empty() {
        return Ok(None);
    }
    let mut out = HashMap::new();
    for (ticker, cells) in &window.cells {
        let nets: Vec<Reading<f64>> = cells
            .iter()
            .zip(&window.covered)
            .map(|(cell, covered)| {
                if !*covered {
                    return Err(StoryCause::FlowSessionNotCovered);
                }
                match cell {
                    FlowCell::Flow(session) => {
                        let net = |name: &str| session.group(name).and_then(|g| g.net_value);
                        match (net("foreign"), net("institution")) {
                            (Some(f), Some(i)) => Ok((f + i) as f64),
                            _ => Err(StoryCause::InputMissing),
                        }
                    }
                    FlowCell::NoTrade => Ok(0.0),
                    FlowCell::Unknown => Err(StoryCause::FlowNotIngested),
                }
            })
            .collect();
        out.insert(ticker.clone(), nets);
    }
    Ok(Some(out))
}

/// The last [`FLOW_LONG`] sessions of `sessions` (all of them when fewer).
pub fn flow_sessions(sessions: &[i32]) -> &[i32] {
    &sessions[sessions.len().saturating_sub(FLOW_LONG)..]
}

// ── US filings · dei · Form 4 ───────────────────────────────────────────────

/// One US filing a rule reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecFiling {
    /// The New York day of its acceptance (`FilingRow::knowable_at_ns`), `Date32`.
    pub day: i32,
    /// Its accession number.
    pub accession: String,
    /// Its form and items as the disclosure kernel reads them (`8-K:3.02,9.01`, `424B5:`).
    pub text: String,
}

/// The US filings list of the market (`sec_filings.v1` + `sec_filers.v1`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecBook {
    /// Ticker → CIK, from the latest read of each filer by the cutoff (its `tickers`).
    pub cik_of: HashMap<String, i64>,
    /// CIK → its latest read by the cutoff.
    pub latest: HashMap<i64, crate::sec_filings::FilerRow>,
    /// CIK → the filings a rule reads: 8-Ks naming a category, counted offering forms.
    pub filings: HashMap<i64, Vec<SecFiling>>,
}

impl SecBook {
    /// Whether `cik`'s list can be counted from `from_day` through the cutoff: `Ok(from_day)`, or
    /// the `sec_filings` cause ([`crate::sec_filings::window_read`]).
    pub fn window(
        &self,
        cik: Option<i64>,
        from_day: i32,
        cutoff_ns: i64,
    ) -> std::result::Result<i32, &'static str> {
        use crate::sec_filings::{CAUSE_NOT_READ, MAX_READ_LAG_NS, window_read};
        let Some((cik, read)) = cik.and_then(|c| self.latest.get(&c).map(|r| (c, r))) else {
            return Err(CAUSE_NOT_READ);
        };
        match window_read(
            std::slice::from_ref(read),
            cik,
            from_day,
            cutoff_ns,
            MAX_READ_LAG_NS,
        )
        .cause()
        {
            None => Ok(from_day),
            Some(cause) => Err(cause),
        }
    }

    /// The filings of `cik` received from `from_day`.
    pub fn of(&self, cik: Option<i64>, from_day: i32) -> impl Iterator<Item = &SecFiling> {
        cik.and_then(|c| self.filings.get(&c))
            .into_iter()
            .flatten()
            .filter(move |f| f.day >= from_day)
    }
}

/// Whether a US filing text is read by a rule: an 8-K naming any category, or a counted offering.
pub fn sec_kept(text: &str) -> bool {
    stock_strategy::disclosure::categories_8k(text).is_some_and(|c| !c.is_empty())
        || stock_strategy::disclosure::sec_offering(text).is_some()
}

/// The US filings received from `from_day` through the as-of date, accepted and first seen by the
/// cutoff, and the filers' latest reads; `None` when no bucket is committed.
///
/// # Errors
///
/// An unreadable bucket.
pub fn read_sec(analysis: &Path, clock: Clock, from_day: i32) -> Result<Option<SecBook>> {
    let Some(held) = sec_decoded(analysis, from_day)? else {
        return Ok(None);
    };
    let mut out = SecBook::default();
    for read in &held.reads {
        if read.read_at_ns > clock.cutoff_ns {
            continue;
        }
        let newer = out
            .latest
            .get(&read.cik)
            .is_none_or(|kept| kept.read_at_ns < read.read_at_ns);
        if newer {
            out.latest.insert(read.cik, read.clone());
        }
    }
    for f in &held.filings {
        if f.known_ns > clock.cutoff_ns || f.first_seen_ns > clock.cutoff_ns {
            continue;
        }
        if !(from_day..=clock.as_of).contains(&f.filing.day) {
            continue;
        }
        out.filings.entry(f.cik).or_default().push(f.filing.clone());
    }
    let mut stamped: HashMap<String, i64> = HashMap::new();
    for (cik, read) in &out.latest {
        for ticker in &read.tickers {
            if stamped.get(ticker).is_none_or(|at| *at < read.read_at_ns) {
                stamped.insert(ticker.clone(), read.read_at_ns);
                out.cik_of.insert(ticker.clone(), *cik);
            }
        }
    }
    Ok(Some(out))
}

/// One kept SEC filing of the decoded store ([`sec_decoded`]), before the cutoff is applied.
struct HeldSecFiling {
    cik: i64,
    known_ns: i64,
    first_seen_ns: i64,
    filing: SecFiling,
}

/// The 64 buckets' filer reads and rule-read filings from `floor_day`, decoded at the generations
/// `CURRENT` named (`gens`: per bucket `(filings, filers)`).
struct SecDecoded {
    gens: Vec<(Option<u64>, Option<u64>)>,
    floor_day: i32,
    reads: Vec<crate::sec_filings::FilerRow>,
    filings: Vec<HeldSecFiling>,
}

/// The decoded SEC store of `analysis`, kept per committed generation: every bucket's `CURRENT`
/// (a few bytes each) is compared, and only a moved generation (or a request reaching before the
/// kept floor) decodes again — one decode at a time, a concurrent request waits for it. The cutoff
/// and the window are applied by the reader ([`read_sec`]), so a kept store answers what a fresh
/// read would. `None` when no bucket is committed.
///
/// 2026-10-20 (desk, US session): every first daily chart, quick drawer and plan of a US symbol
/// decoded and SHA-256 verified the 64 buckets (138 MB, 3.81 M rows) to keep the handful of the
/// symbol's 45-day window — 9–23 s each, several at once when a page opened (the F4 feed's cache
/// was per symbol). The alert feed had the same cost (`alert_feed.rs` `held_at`, 42555d96f).
fn sec_decoded(analysis: &Path, from_day: i32) -> Result<Option<Arc<SecDecoded>>> {
    type Held = HashMap<std::path::PathBuf, Arc<SecDecoded>>;
    static HELD: OnceLock<Mutex<Held>> = OnceLock::new();
    static LOADING: Mutex<()> = Mutex::new(());
    let mut gens = Vec::with_capacity(crate::sec_filings::BUCKETS as usize);
    for bucket in 0..crate::sec_filings::BUCKETS {
        gens.push((
            crate::sec_filings::filings_generation(analysis, bucket)?,
            crate::sec_filings::filers_generation(analysis, bucket)?,
        ));
    }
    if gens.iter().all(|(f, r)| f.is_none() && r.is_none()) {
        return Ok(None);
    }
    let held = HELD.get_or_init(|| Mutex::new(HashMap::new()));
    let current = |held: &Mutex<Held>| {
        held.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(analysis)
            .filter(|kept| kept.gens == gens && kept.floor_day <= from_day)
            .cloned()
    };
    if let Some(kept) = current(held) {
        return Ok(Some(kept));
    }
    let _one = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = current(held) {
        return Ok(Some(kept));
    }
    let tz = market_tz("US")?;
    let mut decoded = SecDecoded {
        gens: Vec::with_capacity(gens.len()),
        floor_day: from_day,
        reads: Vec::new(),
        filings: Vec::new(),
    };
    for bucket in 0..crate::sec_filings::BUCKETS {
        let (filers_at, reads) = crate::sec_filings::read_filers_held(analysis, bucket)?;
        let (filings_at, filings) = crate::sec_filings::read_filings_held(analysis, bucket)?;
        decoded.gens.push((filings_at, filers_at));
        decoded.reads.extend(reads);
        for filing in filings {
            let known = filing.knowable_at_ns();
            let Some(day) = session_date(tz, known).map(date32) else {
                continue;
            };
            if day < from_day {
                continue;
            }
            let text = filing.form_items();
            if !sec_kept(&text) {
                continue;
            }
            decoded.filings.push(HeldSecFiling {
                cik: filing.cik,
                known_ns: known,
                first_seen_ns: filing.first_seen_ns,
                filing: SecFiling {
                    day,
                    accession: filing.accession,
                    text,
                },
            });
        }
    }
    let decoded = Arc::new(decoded);
    held.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(analysis.to_path_buf(), Arc::clone(&decoded));
    Ok(Some(decoded))
}

/// The 8-K 3.01 readings of the SEC events (`events` `source=sec_edgar`, `FILING_8K`'s
/// `payload_json` `item_301.class`, the poll's reading of the filing's text) received from
/// `from_day`'s year by the cutoff: accession → reading.
///
/// # Errors
///
/// An unreadable partition or a payload that is not JSON.
pub fn read_301_readings(
    canonical: &Path,
    clock: Clock,
    from_day: i32,
) -> Result<HashMap<String, String>> {
    let year_of = |day: i32| date_of(day).map_or(1970, |d| d.year());
    let mut out = HashMap::new();
    for year in year_of(from_day)..=(year_of(clock.as_of) + 1) {
        let partition = format!("market=US/source=sec_edgar/period={year:04}");
        let Some((_, batches)) = read_committed(canonical, EVENTS_DATASET, &partition)? else {
            continue;
        };
        for batch in &batches {
            let kinds = column::<StringArray>(batch, "event_kind")?;
            let ids = column::<StringArray>(batch, "source_event_id")?;
            let ingested = column::<Int64Array>(batch, "ingested_at_ns")?;
            let payloads = column::<StringArray>(batch, "payload_json")?;
            for i in 0..batch.num_rows() {
                if kinds.value(i) != "FILING_8K" || ingested.value(i) > clock.cutoff_ns {
                    continue;
                }
                let payload: Value = serde_json::from_str(payloads.value(i))
                    .map_err(|e| invalid(format!("{EVENTS_DATASET}/{partition}: payload: {e}")))?;
                if let Some(class) = payload["item_301"]["class"].as_str() {
                    out.insert(ids.value(i).trim().to_string(), class.to_string());
                }
            }
        }
    }
    Ok(out)
}

/// The dei shares outstanding of each US ticker (`sec_facts.v1`, `dei:EntityCommonStockSharesOutstanding`,
/// the cover page's count): `(the count's day, its filing day, shares)`, fetched by the cutoff;
/// `None` when no bucket is committed.
///
/// # Errors
///
/// An unreadable bucket.
pub fn read_dei(analysis: &Path, cutoff_ns: i64) -> Result<Option<DeiCounts>> {
    let mut out: DeiCounts = HashMap::new();
    let mut any = false;
    for bucket in 0..crate::statements::BUCKETS {
        let Some(rows) = crate::sec_facts::read(analysis, bucket)? else {
            continue;
        };
        any = true;
        for row in rows {
            if row.taxonomy == "dei"
                && row.tag == crate::sec_facts::DEI_SHARES
                && row.unit == "shares"
                && row.fetched_at_ns <= cutoff_ns
                && row.value.is_finite()
                && row.value > 0.0
            {
                out.entry(row.instrument_id)
                    .or_default()
                    .push((row.end, row.filed, row.value));
            }
        }
    }
    Ok(any.then_some(out))
}

/// Days of slack around the dei window's start (the cover counts are dated by each filing).
pub const DEI_SLACK_DAYS: i32 = 45;

/// The dei share count of one ticker at the as-of date and `months` before it ([`Shares`]): the
/// newest count filed by the as-of date, against the count of a day within [`DEI_SLACK_DAYS`] of
/// `months` before it (the nearest); none there is `DEI_HISTORY_SHORT`.
pub fn dei_change(counts: Option<&[(i32, i32, f64)]>, as_of: i32, months: u32) -> Shares {
    let Some(counts) = counts else {
        return Shares::Unjudged(JunkCause::DeiHistoryShort);
    };
    let known: Vec<(i32, i32, f64)> = counts
        .iter()
        .copied()
        .filter(|(_, filed, _)| *filed <= as_of)
        .collect();
    let Some(end) = known
        .iter()
        .copied()
        .max_by_key(|(day, filed, _)| (*day, *filed))
    else {
        return Shares::Unjudged(JunkCause::DeiHistoryShort);
    };
    let Some(target) = crate::junk::months_before(end.0, months) else {
        return Shares::Unjudged(JunkCause::DeiHistoryShort);
    };
    let start = known
        .iter()
        .copied()
        .filter(|(day, _, _)| (day - target).abs() <= DEI_SLACK_DAYS)
        .min_by_key(|(day, filed, _)| ((day - target).abs(), std::cmp::Reverse(*filed)));
    match start {
        Some(start) => Shares::Change {
            start: (start.0, start.2),
            end: (end.0, end.2),
        },
        None => Shares::Unjudged(JunkCause::DeiHistoryShort),
    }
}

/// US Form 4 trades (`ownership.v1` `INSIDER` rows of `sec_form4`): ticker → `(transaction day,
/// signed shares)` of the open-market purchases `P` and sales `S` available by the cutoff — every
/// ticker with any Form 4 row is in the map (the scope), with or without a trade; `None` when no
/// bucket is committed.
///
/// # Errors
///
/// An unreadable bucket.
pub fn read_form4(analysis: &Path, clock: Clock) -> Result<Option<Form4Trades>> {
    use stock_lake::analysis_schema::OWNERSHIP_DATASET;
    let mut out: Form4Trades = HashMap::new();
    let mut any = false;
    for bucket in 0..crate::statements::BUCKETS {
        let partition = crate::statements::partition("US", bucket);
        let Some((_, batches)) = read_committed(analysis, OWNERSHIP_DATASET, &partition)? else {
            continue;
        };
        any = true;
        for batch in &batches {
            for row in crate::ownership::rows_of(batch)? {
                if row.kind != crate::ownership::Kind::Insider
                    || row.available_at_ns > clock.cutoff_ns
                {
                    continue;
                }
                let trades = out.entry(row.instrument_id.clone()).or_default();
                let day = row.event_date.unwrap_or(row.filed_on);
                if let (Some("P" | "S"), Some(shares)) =
                    (row.transaction_code.as_deref(), row.shares_change)
                    && day <= clock.as_of
                {
                    trades.push((day, shares));
                }
            }
        }
    }
    Ok(any.then_some(out))
}

// ── KR news: the days a run holds ──────────────────────────────────────────

/// Days of items a run counts back from the newest read (as-of day included): the days every
/// prune so far left whole — the Naver Search API's 21 days
/// (`docs/research/2026-10-18-source-terms-addendum.md` K1, [`crate::company_news::KR_KEEP_DAYS`])
/// less the job interval the prune and the pass judge ahead
/// ([`crate::company_news::KR_PRUNE_INTERVAL_NS`]), so a day whose items the prune began to delete
/// is never counted from the ones still held (lead 2026-10-18: 20). Nothing counted from a KR item
/// is stored (G2-T4 2026-10-19, K1 2.3: derived works too): every run counts the held items, and the
/// story's and `news_activity`'s windows sit inside these days
/// ([`crate::story_inputs::NEWS_BASE_DAYS`]).
pub const NAVER_ITEM_DAYS: i32 = (crate::company_news::KR_KEEP_DAYS
    - crate::company_news::KR_PRUNE_INTERVAL_NS / 86_400_000_000_000)
    as i32;

#[cfg(test)]
mod tests {
    use super::*;

    fn series(closes: &[f64], cuts: &[usize]) -> ViewSeries {
        let first = NaiveDate::from_ymd_opt(2020, 1, 1).expect("a date");
        let days: Vec<NaiveDate> = (0..closes.len())
            .map(|i| first + chrono::Duration::days(i as i64))
            .collect();
        ViewSeries {
            cuts: cuts.iter().map(|i| days[*i]).collect(),
            days,
            open: closes.to_vec(),
            high: closes.to_vec(),
            low: closes.to_vec(),
            close: closes.to_vec(),
            volume: vec![1_000.0; closes.len()],
            turnover: closes.iter().map(|c| Some(c * 1_000.0)).collect(),
        }
    }

    #[test]
    fn lane_facts_read_the_session_bar_and_name_why_not() {
        let closes: Vec<f64> = (0..100).map(|i| 100.0 + f64::from(i)).collect();
        let s = series(&closes, &[]);
        let session = s.days[99];
        let lane = lane_facts(&s, session);
        assert_eq!(lane.last, Some((date32(session), 199.0)));
        assert_eq!(lane.drawdown, Drawdown::Unjudged(JunkCause::D1HistoryShort));
        assert!((lane.ret20.expect("known") - (199.0 / 179.0 - 1.0)).abs() < 1e-12);
        assert_eq!(
            lane.price,
            Err(StoryCause::D1HistoryShort),
            "100 of 252 bars"
        );
        assert_eq!(lane.ud50, Err(StoryCause::NoDownVolume));
        assert!((lane.adv20.expect("known") - 189.5 * 1_000.0).abs() < 1e-6);
        // A cut inside the 20-bar window: no return.
        let cut = series(&closes, &[90]);
        assert_eq!(lane_facts(&cut, session).ret20, None);
        assert_eq!(lane_facts(&cut, session).ud50, Err(StoryCause::SeriesCut));
        // No bar at the session: the last bar stands, the session readings do not.
        let later = session + chrono::Duration::days(3);
        let lane = lane_facts(&s, later);
        assert_eq!(lane.last, Some((date32(session), 199.0)));
        assert_eq!(lane.drawdown, Drawdown::Unjudged(JunkCause::NoBar));
        assert_eq!(lane.ud50, Err(StoryCause::NoBar));
    }

    /// The price states over the last 252 closes: 251 closes at 100 then 110 — SMA200 = 100.05,
    /// SMA50 = 100.2, the high 110: `ext200 = (110 / 100.05 − 1) × 100`, `off_high = 0`, trend
    /// up; a cut inside the window is `SERIES_CUT`; a non-positive close `INPUT_MISSING`.
    #[test]
    fn the_price_states_read_the_last_252_closes() {
        let mut closes = vec![100.0; PRICE_BARS - 1];
        closes.push(110.0);
        let p = price_states(&closes).expect("252 closes");
        assert!(
            (p.ext200_pct - (110.0 / 100.05 - 1.0) * 100.0).abs() < 1e-9,
            "{p:?}"
        );
        assert!(p.off_high_pct.abs() < 1e-12);
        assert!(p.trend_up);
        let s = series(&closes, &[]);
        let lane = lane_facts(&s, s.days[PRICE_BARS - 1]);
        assert_eq!(lane.price, Ok(p));
        let cut = series(&closes, &[100]);
        assert_eq!(
            lane_facts(&cut, cut.days[PRICE_BARS - 1]).price,
            Err(StoryCause::SeriesCut)
        );
        closes[0] = 0.0;
        assert_eq!(price_states(&closes), Err(StoryCause::InputMissing));
    }

    #[test]
    fn titles_the_rules_read() {
        assert!(designation_title("관리종목지정(상장폐지 사유 발생)"));
        assert!(designation_title("불성실공시법인지정"));
        assert!(!designation_title("불성실공시법인지정예고"));
        assert!(!designation_title("관리종목지정해제"));
        assert!(control_change_title("최대주주변경"));
        assert!(!control_change_title(
            "최대주주변경을수반하는주식담보제공계약체결"
        ));
        assert!(!control_change_title(
            "최대주주변경을수반하는주식양수도계약체결"
        ));
        assert!(control_change_title("최대주주 변경"));
        assert!(is_correction("[기재정정]주요사항보고서(유상증자결정)"));
        assert!(!is_correction("주요사항보고서(유상증자결정)"));
        assert!(title_kept("단일판매ㆍ공급계약체결"));
        assert!(!title_kept("임원ㆍ주요주주특정증권등소유상황보고서"));
    }

    #[test]
    fn shares_change_states_why_it_cannot_read() {
        let day = |text: &str| crate::time::parse_date(text).expect("a date");
        let mut reference = Reference {
            first_month: Some("2025-06".into()),
            ..Reference::default()
        };
        reference.shares.insert(
            "000020".into(),
            vec![(day("2025-06-02"), 100.0), (day("2026-10-16"), 140.0)],
        );
        assert_eq!(
            reference.shares_change("000020", day("2024-10-18"), day("2026-10-18")),
            Shares::Unjudged(JunkCause::SharesWindowShort)
        );
        assert_eq!(
            reference.shares_change("000020", day("2025-07-01"), day("2026-10-18")),
            Shares::Change {
                start: (day("2025-06-02"), 100.0),
                end: (day("2026-10-16"), 140.0)
            }
        );
        assert_eq!(
            reference.shares_change("000660", day("2025-07-01"), day("2026-10-18")),
            Shares::Unjudged(JunkCause::InputMissing)
        );
        assert_eq!(yyyymmdd(day("2026-10-18")), Some(20_261_018));
    }
}
