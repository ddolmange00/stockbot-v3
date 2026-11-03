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
    let months = dart_window(analysis, clock, from_day)?;
    Ok(dart_titles(&months, clock, from_day))
}

/// [`read_dart`] built once per held month, window and cutoff signature and then served from
/// memory: the same titles, shared (`Kept`). The cutoff keeps a row by its `available_at_ns`, so
/// two cutoffs with as many of the window's stamps at or below them (`DartMonth::stamps`) keep
/// the same rows — a kept answer is what a fresh read gives.
///
/// 2026-10-29 (desk, KR): every daily chart, quick drawer and plan of a KR symbol decoded the
/// window's two or three months of the whole market's DART list to keep the one symbol's titles
/// (F4 feed 492 ms, the quick drawer's `mini_overlay` 1,014 ms cold and 1,147 ms warm).
///
/// # Errors
///
/// An unreadable partition.
pub fn read_dart_shared(
    analysis: &Path,
    clock: Clock,
    from_day: i32,
) -> Result<Option<Arc<DartTitles>>> {
    static KEPT: Kept<DartKey, Option<Arc<DartTitles>>> = Kept::new();
    let months = dart_window(analysis, clock, from_day)?;
    let key = DartKey {
        analysis: analysis.to_path_buf(),
        cuts: months
            .iter()
            .map(|m| m.stamps.partition_point(|at| *at <= clock.cutoff_ns))
            .collect(),
        months,
        from_day,
        as_of: clock.as_of,
    };
    Ok(KEPT.get(key, |key| {
        dart_titles(&key.months, clock, from_day).map(Arc::new)
    }))
}

/// What a kept [`read_dart_shared`] answer was built from.
struct DartKey {
    analysis: std::path::PathBuf,
    /// The held months of the window, in order (by identity: a moved generation is another).
    months: Vec<Arc<DartMonth>>,
    /// Per month, its stamps at or below the cutoff.
    cuts: Vec<usize>,
    from_day: i32,
    as_of: i32,
}

impl PartialEq for DartKey {
    fn eq(&self, other: &DartKey) -> bool {
        self.analysis == other.analysis
            && self.cuts == other.cuts
            && self.from_day == other.from_day
            && self.as_of == other.as_of
            && self.months.len() == other.months.len()
            && self
                .months
                .iter()
                .zip(&other.months)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

/// The held months of the DART window ([`read_dart`]): `from_day − 7` through the as-of date.
fn dart_window(analysis: &Path, clock: Clock, from_day: i32) -> Result<Vec<Arc<DartMonth>>> {
    let (Some(from), Some(to)) = (date_of(from_day - 7), date_of(clock.as_of)) else {
        return Err(invalid("dart_filings: window out of range"));
    };
    crate::dart_filings::months(from, to)
        .iter()
        .map(|month| dart_month(analysis, month))
        .collect()
}

/// One DART month as the readers keep it ([`dart_month`]): the rows [`dart_titles`] can use, in
/// the partition's order, before the cutoff and the as-of date are applied.
struct DartMonth {
    /// The generation `CURRENT` named when it was decoded (`None` = nothing committed).
    generation: Option<u64>,
    /// The partition held rows (a month the list counts as read).
    listed: bool,
    rows: Vec<DartHeld>,
    /// The rows' `available_at_ns`, ascending.
    stamps: Vec<i64>,
}

/// The DART months [`dart_month`] keeps, by analysis lake and month.
type DartHeldMonths = HashMap<(std::path::PathBuf, String), Arc<DartMonth>>;

fn dart_held() -> &'static Mutex<DartHeldMonths> {
    static HELD: OnceLock<Mutex<DartHeldMonths>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The decoded SEC stores [`sec_decoded`] keeps, by analysis lake.
type SecHeld = HashMap<std::path::PathBuf, Arc<SecDecoded>>;

fn sec_held() -> &'static Mutex<SecHeld> {
    static HELD: OnceLock<Mutex<SecHeld>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What the F4 readers keep decoded (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3): the DART
/// months and the SEC stores, rows by count and their shallow bytes (`size_of` of a row: the
/// strings a row owns are not walked).
pub fn held_census() -> Value {
    // One lock at a time: neither is held while the other is taken.
    let (dart_months, dart_rows) = {
        let dart = dart_held().lock().unwrap_or_else(PoisonError::into_inner);
        let rows: usize = dart.values().map(|month| month.rows.len()).sum();
        (dart.len(), rows)
    };
    let stores: Vec<Arc<SecDecoded>> = sec_held()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .cloned()
        .collect();
    let (mut reads, mut filings, mut buckets) = (0_usize, 0_usize, 0_usize);
    for decoded in &stores {
        buckets += decoded.buckets.len();
        for bucket in &decoded.buckets {
            reads += bucket.reads.len();
            filings += bucket.filings.len();
        }
    }
    serde_json::json!({
        "dart_months": {
            "entries": dart_months,
            "rows": dart_rows,
            "shallow_bytes": dart_rows * size_of::<DartHeld>(),
        },
        "sec": {
            "stores": stores.len(),
            "buckets": buckets,
            "filer_reads": reads,
            "filings": filings,
            "shallow_bytes": reads * size_of::<crate::sec_filings::FilerRow>()
                + filings * size_of::<HeldSecFiling>(),
        },
    })
}

/// One usable row of a DART month: its first complete instant, its receipt day and what it is.
struct DartHeld {
    available_at_ns: i64,
    day: i32,
    row: DartRow,
}

enum DartRow {
    /// A read that saw the whole day's list of the class.
    Complete(String),
    /// A rule-read title that is no correction, of the ticker.
    Filing(String, KrFiling),
}

/// The DART month `month` of `analysis`, kept per committed generation: its `CURRENT` (a few
/// bytes) is compared, and only a moved generation decodes again — one decode at a time, a
/// concurrent request waits for it and takes its result.
fn dart_month(analysis: &Path, month: &str) -> Result<Arc<DartMonth>> {
    static LOADING: Mutex<()> = Mutex::new(());
    let generation = crate::dart_filings::month_generation(analysis, month)?;
    let key = (analysis.to_path_buf(), month.to_owned());
    let held = dart_held();
    let current = || {
        held.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .filter(|kept| kept.generation == generation)
            .cloned()
    };
    if let Some(kept) = current() {
        return Ok(kept);
    }
    let _one = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = current() {
        return Ok(kept);
    }
    let (generation, rows) = crate::dart_filings::read_month_held(analysis, month)?;
    #[cfg(test)]
    tests::DECODES.with(|n| n.set((n.get().0 + 1, n.get().1)));
    let listed = !rows.is_empty();
    let mut kept = Vec::new();
    for row in rows {
        if row.is_read() {
            if row.is_complete() {
                kept.push(DartHeld {
                    available_at_ns: row.available_at_ns,
                    day: row.rcept_dt,
                    row: DartRow::Complete(row.corp_cls),
                });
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
        kept.push(DartHeld {
            available_at_ns: row.available_at_ns,
            day: row.rcept_dt,
            row: DartRow::Filing(
                ticker,
                KrFiling {
                    receipt,
                    day: row.rcept_dt,
                    endpoint: "DART".to_string(),
                    title,
                    purpose: None,
                },
            ),
        });
    }
    let mut stamps: Vec<i64> = kept.iter().map(|row| row.available_at_ns).collect();
    stamps.sort_unstable();
    let month = Arc::new(DartMonth {
        generation,
        listed,
        rows: kept,
        stamps,
    });
    held.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, Arc::clone(&month));
    Ok(month)
}

/// The DART titles of the held `months` as of `clock` ([`read_dart`]'s rule).
fn dart_titles(months: &[Arc<DartMonth>], clock: Clock, from_day: i32) -> Option<DartTitles> {
    let mut out = DartTitles::default();
    let mut classes: BTreeMap<i32, BTreeSet<String>> = BTreeMap::new();
    for month in months {
        if !month.listed {
            continue;
        }
        out.months_read += 1;
        for held in &month.rows {
            if held.available_at_ns > clock.cutoff_ns || held.day > clock.as_of {
                continue;
            }
            match &held.row {
                DartRow::Complete(class) => {
                    classes.entry(held.day).or_default().insert(class.clone());
                }
                DartRow::Filing(ticker, filing) => out
                    .by_ticker
                    .entry(ticker.clone())
                    .or_default()
                    .push(filing.clone()),
            }
        }
    }
    if out.months_read == 0 {
        return None;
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
    Some(out)
}

/// One answer kept with what it was built from: a reader asking with an equal key gets it at
/// once; a reader with another key builds — one build at a time, a concurrent reader waits for it
/// and takes its answer when the key is its own. Only the last key is kept.
struct Kept<K, V> {
    slot: Mutex<Option<(K, V)>>,
    building: Mutex<()>,
}

impl<K: PartialEq, V: Clone> Kept<K, V> {
    const fn new() -> Kept<K, V> {
        Kept {
            slot: Mutex::new(None),
            building: Mutex::new(()),
        }
    }

    /// The answer of `key`, `build` making it when none is kept for it.
    fn get(&self, key: K, build: impl FnOnce(&K) -> V) -> V {
        let kept = |key: &K| {
            self.slot
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .filter(|(kept, _)| kept == key)
                .map(|(_, value)| value.clone())
        };
        if let Some(value) = kept(&key) {
            return value;
        }
        let _one = self.building.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(value) = kept(&key) {
            return value;
        }
        let value = build(&key);
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, value.clone()));
        value
    }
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
    Ok(sec_decoded(analysis, from_day)?.map(|held| sec_book(&held, clock, from_day)))
}

/// [`read_sec`] built once per decoded store, window and cutoff signature and then served from
/// memory: the same book, shared (`Kept`). The cutoff keeps a read by its `read_at_ns` and a
/// filing by the later of its acceptance and first sighting, so two cutoffs with as many of the
/// store's stamps at or below them (`SecDecoded::stamps`) keep the same rows — a kept book is
/// what a fresh read gives.
///
/// 2026-10-29 (desk, US): with the store decoded, every daily chart, quick drawer and plan of a US
/// symbol still rebuilt the whole market's book (every filer read scanned, the latest of each
/// cloned, the ticker map) to keep one ticker — the F4 feed's 113 ms when warm, three times a page.
///
/// # Errors
///
/// An unreadable bucket.
pub fn read_sec_shared(
    analysis: &Path,
    clock: Clock,
    from_day: i32,
) -> Result<Option<Arc<SecBook>>> {
    static KEPT: Kept<SecKey, Arc<SecBook>> = Kept::new();
    let Some(held) = sec_decoded(analysis, from_day)? else {
        return Ok(None);
    };
    let key = SecKey {
        analysis: analysis.to_path_buf(),
        cut: held.stamps.partition_point(|at| *at <= clock.cutoff_ns),
        held,
        from_day,
        as_of: clock.as_of,
    };
    Ok(Some(KEPT.get(key, |key| {
        Arc::new(sec_book(&key.held, clock, from_day))
    })))
}

/// What a kept [`read_sec_shared`] book was built from.
struct SecKey {
    analysis: std::path::PathBuf,
    /// The decoded store (by identity: a moved generation is another).
    held: Arc<SecDecoded>,
    /// Its stamps at or below the cutoff.
    cut: usize,
    from_day: i32,
    as_of: i32,
}

impl PartialEq for SecKey {
    fn eq(&self, other: &SecKey) -> bool {
        self.analysis == other.analysis
            && Arc::ptr_eq(&self.held, &other.held)
            && self.cut == other.cut
            && self.from_day == other.from_day
            && self.as_of == other.as_of
    }
}

/// The book of the decoded store as of `clock` ([`read_sec`]'s rule).
fn sec_book(held: &SecDecoded, clock: Clock, from_day: i32) -> SecBook {
    let mut out = SecBook::default();
    for read in held.buckets.iter().flat_map(|bucket| &bucket.reads) {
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
    for f in held.buckets.iter().flat_map(|bucket| &bucket.filings) {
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
    out
}

/// One kept SEC filing of the decoded store ([`sec_decoded`]), before the cutoff is applied.
struct HeldSecFiling {
    cik: i64,
    known_ns: i64,
    first_seen_ns: i64,
    filing: SecFiling,
}

/// One bucket's filer reads and rule-read filings from `floor_day`, decoded at the generations
/// `CURRENT` named (`gens`: `(filings, filers)`).
struct SecBucket {
    gens: (Option<u64>, Option<u64>),
    floor_day: i32,
    reads: Vec<crate::sec_filings::FilerRow>,
    filings: Vec<HeldSecFiling>,
}

/// How many threads decode the SEC buckets that moved ([`sec_decoded`]) at most.
const SEC_DECODE_THREADS: usize = 8;

/// The 64 buckets, in bucket order, and every row's cutoff stamp.
struct SecDecoded {
    buckets: Vec<Arc<SecBucket>>,
    /// Ascending: each read's `read_at_ns`, each filing's later of `known_ns` and
    /// `first_seen_ns` — what [`read_sec`]'s cutoff compares.
    stamps: Vec<i64>,
}

/// The decoded SEC store of `analysis`, kept per committed generation of each bucket: every
/// bucket's `CURRENT` (a few bytes each) is compared, and only a bucket whose generation moved (or
/// a request reaching before its kept floor) decodes again — the other buckets are kept as they
/// are; one decode at a time, a concurrent request waits for it. The cutoff and the window are
/// applied by the reader ([`read_sec`]), so a kept store answers what a fresh read would. `None`
/// when no bucket is committed.
///
/// 2026-10-20 (desk, US session): every first daily chart, quick drawer and plan of a US symbol
/// decoded and SHA-256 verified the 64 buckets (138 MB, 3.81 M rows) to keep the handful of the
/// symbol's 45-day window — 9–23 s each, several at once when a page opened (the F4 feed's cache
/// was per symbol). The alert feed had the same cost (`alert_feed.rs` `held_at`, 42555d96f).
/// 2026-10-29: the store was still decoded whole when any one bucket moved — the filings run
/// rewrites the buckets one after another, so a US page opened during it decoded all 64 again
/// (F4 feed 20,684 ms cold, NVDA 07:21 UTC); a bucket's filings are now built only inside the
/// window ([`crate::sec_filings::read_filings_held_where`]). 2026-11-04: the buckets that moved
/// are decoded up to [`SEC_DECODE_THREADS`] at a time.
fn sec_decoded(analysis: &Path, from_day: i32) -> Result<Option<Arc<SecDecoded>>> {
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
    let stands = |bucket: &SecBucket, probed: &(Option<u64>, Option<u64>)| {
        bucket.gens == *probed && bucket.floor_day <= from_day
    };
    let held = sec_held();
    let kept = || {
        held.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(analysis)
            .cloned()
    };
    let current = |kept: Option<Arc<SecDecoded>>| {
        kept.filter(|kept| {
            kept.buckets.len() == gens.len()
                && kept.buckets.iter().zip(&gens).all(|(b, g)| stands(b, g))
        })
    };
    if let Some(kept) = current(kept()) {
        return Ok(Some(kept));
    }
    let _one = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
    let before = kept();
    if let Some(kept) = current(before.clone()) {
        return Ok(Some(kept));
    }
    let tz = market_tz("US")?;
    let mut buckets: Vec<Option<Arc<SecBucket>>> = (0..crate::sec_filings::BUCKETS)
        .zip(&gens)
        .map(|(bucket, probed)| {
            before
                .as_ref()
                .and_then(|kept| kept.buckets.get(bucket as usize))
                .filter(|kept| stands(kept, probed))
                .map(Arc::clone)
        })
        .collect();
    // The buckets that moved, decoded a few at a time (each its own generation's files): a cold
    // start decodes all 64 — 17–20 s one after another on the desk (`setups.mini_overlay`
    // `f4_feed`, 10-31..11-01), 48 s on 11-03's start beside the other warm reads.
    let todo: Vec<u32> = (0..crate::sec_filings::BUCKETS)
        .filter(|bucket| buckets[*bucket as usize].is_none())
        .collect();
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, SEC_DECODE_THREADS);
    let decoded: Vec<(u32, Result<SecBucket>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = todo
            .chunks(todo.len().div_ceil(threads).max(1))
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|bucket| (*bucket, sec_bucket(analysis, *bucket, from_day, tz)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap_or_default())
            .collect()
    });
    if decoded.len() != todo.len() {
        return Err(invalid(format!(
            "SEC filings: {} of {} moved buckets decoded (a decoding thread panicked)",
            decoded.len(),
            todo.len()
        )));
    }
    for (bucket, read) in decoded {
        #[cfg(test)]
        tests::DECODES.with(|n| n.set((n.get().0, n.get().1 + 1)));
        buckets[bucket as usize] = Some(Arc::new(read?));
    }
    let buckets: Vec<Arc<SecBucket>> = buckets.into_iter().flatten().collect();
    let mut stamps: Vec<i64> = buckets
        .iter()
        .flat_map(|bucket| {
            let reads = bucket.reads.iter().map(|read| read.read_at_ns);
            let filings = bucket
                .filings
                .iter()
                .map(|f| f.known_ns.max(f.first_seen_ns));
            reads.chain(filings)
        })
        .collect();
    stamps.sort_unstable();
    let decoded = Arc::new(SecDecoded { buckets, stamps });
    held.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(analysis.to_path_buf(), Arc::clone(&decoded));
    Ok(Some(decoded))
}

/// One bucket decoded: every filer read, and the rule-read filings whose New York day of
/// knowledge is `from_day` or later (the rows before it are never built).
fn sec_bucket(analysis: &Path, bucket: u32, from_day: i32, tz: chrono_tz::Tz) -> Result<SecBucket> {
    let (filers_at, reads) = crate::sec_filings::read_filers_held(analysis, bucket)?;
    let in_window = |known: i64| session_date(tz, known).is_some_and(|day| date32(day) >= from_day);
    let (filings_at, filings) =
        crate::sec_filings::read_filings_held_where(analysis, bucket, in_window)?;
    let mut kept = Vec::new();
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
        kept.push(HeldSecFiling {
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
    Ok(SecBucket {
        gens: (filings_at, filers_at),
        floor_day: from_day,
        reads,
        filings: kept,
    })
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

    thread_local! {
        /// `(DART months, SEC buckets)` decoded on this thread ([`dart_month`], [`sec_bucket`]).
        pub(super) static DECODES: std::cell::Cell<(usize, usize)> =
            const { std::cell::Cell::new((0, 0)) };
    }

    fn decodes() -> (usize, usize) {
        DECODES.with(std::cell::Cell::get)
    }

    struct Lake(std::path::PathBuf);

    impl Drop for Lake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn lake(name: &str) -> Lake {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("sa-sources-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp lake");
        Lake(dir)
    }

    fn naive(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// UTC ns of `day` (`YYYY-MM-DD`) at `hour`:00.
    fn at(day: &str, hour: u32) -> i64 {
        naive(day)
            .and_hms_opt(hour, 0, 0)
            .expect("an hour")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("in range")
    }

    fn clock(as_of: &str, cutoff_ns: i64) -> Clock {
        Clock {
            as_of: date32(naive(as_of)),
            cutoff_ns,
            now_ns: cutoff_ns,
        }
    }

    /// `read_dart` as it read before the months were kept (2026-10-29): every month of the window
    /// decoded on each call — the reference the kept reader must equal.
    fn dart_as_read_whole(analysis: &Path, clock: Clock, from_day: i32) -> Option<DartTitles> {
        let from = date_of(from_day - 7).expect("in range");
        let to = date_of(clock.as_of).expect("in range");
        let mut out = DartTitles::default();
        let mut classes: BTreeMap<i32, BTreeSet<String>> = BTreeMap::new();
        for month in crate::dart_filings::months(from, to) {
            let rows = crate::dart_filings::read_month(analysis, &month).expect("month");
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
            return None;
        }
        let complete: BTreeSet<i32> = classes
            .into_iter()
            .filter(|(_, c)| c.len() == crate::dart_filings::CLASSES.len())
            .map(|(day, _)| day)
            .collect();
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
        Some(out)
    }

    fn dart_entry(rcept_no: &str, stock: &str, title: &str, day: &str) -> Value {
        serde_json::json!({"rcept_no": rcept_no, "corp_code": "00126380", "corp_name": "test",
            "stock_code": stock, "corp_cls": "Y", "report_nm": title, "flr_nm": "test",
            "rcept_dt": day.replace('-', ""), "rm": ""})
    }

    /// The KR list is decoded once per month generation and the titles built once per cutoff
    /// signature; every answer equals the whole read's at every cutoff and as-of date, and a moved
    /// month decodes that month alone.
    #[test]
    fn the_dart_list_is_kept_per_month_generation_and_answers_as_a_whole_read() {
        use crate::dart_filings::{EMPTY, INCOMPLETE, OK, commit, filing, read_row};
        let lake = lake("dart");
        let analysis = lake.0.as_path();
        let mut rows = Vec::new();
        // Complete reads of every class for the weekdays 09-14 … 10-28, received the evening of
        // their day; 10-23's K read only EMPTY-complete, 10-26's N read not complete.
        let mut day = naive("2026-09-14");
        let last = naive("2026-10-28");
        while day <= last {
            if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
                let label = day.format("%Y-%m-%d").to_string();
                for class in crate::dart_filings::CLASSES {
                    let status = match (label.as_str(), class) {
                        ("2026-10-23", "K") => EMPTY,
                        ("2026-10-26", "N") => INCOMPLETE,
                        _ => OK,
                    };
                    rows.push(read_row(
                        day,
                        class,
                        status,
                        Some(1),
                        Some(1),
                        at(&label, 12),
                        at(&label, 12),
                    ));
                }
            }
            day = day.succ_opt().expect("a day");
        }
        let titles = [
            (
                "20260915000001",
                "005930",
                "유상증자결정",
                "2026-09-15",
                at("2026-09-15", 7),
            ),
            (
                "20261027000002",
                "005930",
                "유상증자결정",
                "2026-10-27",
                at("2026-10-27", 6),
            ),
            (
                "20261027000003",
                "005930",
                "[기재정정]유상증자결정",
                "2026-10-27",
                at("2026-10-27", 8),
            ),
            (
                "20261028000004",
                "000660",
                "감자결정",
                "2026-10-28",
                at("2026-10-28", 5),
            ),
            (
                "20261028000005",
                "000660",
                "기업설명회(IR)개최",
                "2026-10-28",
                at("2026-10-28", 5),
            ),
        ];
        for (no, stock, title, day, received) in titles {
            rows.push(filing(&dart_entry(no, stock, title, day), received, received).expect("row"));
        }
        commit(analysis, rows).expect("commit");
        let now = at("2026-10-29", 3);
        let today = clock("2026-10-29", now);
        let from_day = today.as_of - 45;

        let before = decodes();
        let first = read_dart_shared(analysis, today, from_day)
            .expect("read")
            .expect("collected");
        assert_eq!(decodes().0 - before.0, 2, "09 and 10 decoded once each");
        let again = read_dart_shared(analysis, clock("2026-10-29", now + 1), from_day)
            .expect("read")
            .expect("collected");
        assert!(
            Arc::ptr_eq(&first, &again),
            "no stamp passed: the kept titles"
        );
        assert_eq!(decodes().0 - before.0, 2, "nothing decoded again");
        assert_eq!(
            Some((*first).clone()),
            dart_as_read_whole(analysis, today, from_day)
        );

        // Every cutoff around the rows' stamps and two as-of dates: the whole read's answer.
        for (as_of, cutoff) in [
            ("2026-10-29", at("2026-10-27", 5)),
            ("2026-10-29", at("2026-10-27", 6)),
            ("2026-10-29", at("2026-10-27", 7)),
            ("2026-10-29", at("2026-10-28", 4)),
            ("2026-10-29", now),
            ("2026-10-28", at("2026-10-28", 4)),
            ("2026-10-28", at("2026-10-28", 23)),
        ] {
            let clock = clock(as_of, cutoff);
            let from_day = clock.as_of - 45;
            let whole = dart_as_read_whole(analysis, clock, from_day);
            let shared = read_dart_shared(analysis, clock, from_day).expect("read");
            assert_eq!(shared.map(|t| (*t).clone()), whole, "{as_of} {cutoff}");
            assert_eq!(read_dart(analysis, clock, from_day).expect("read"), whole);
        }
        assert_eq!(
            decodes().0 - before.0,
            2,
            "the cutoffs and as-of dates decode nothing"
        );

        // A new title in October: that month alone decodes again, and it is read.
        commit(
            analysis,
            vec![
                filing(
                    &dart_entry("20261028000006", "035720", "유상증자결정", "2026-10-28"),
                    at("2026-10-28", 9),
                    at("2026-10-28", 9),
                )
                .expect("row"),
            ],
        )
        .expect("commit");
        let moved = read_dart_shared(analysis, today, from_day)
            .expect("read")
            .expect("collected");
        assert_eq!(decodes().0 - before.0, 3, "October alone decoded again");
        assert!(moved.by_ticker.contains_key("035720"));
        assert_eq!(
            Some((*moved).clone()),
            dart_as_read_whole(analysis, today, from_day)
        );
    }

    /// `read_sec` as it read before the buckets were kept one by one and windowed (2026-10-29):
    /// every bucket's every filing decoded — the reference the kept reader must equal.
    fn sec_as_read_whole(analysis: &Path, clock: Clock, from_day: i32) -> Option<SecBook> {
        let tz = market_tz("US").expect("US");
        let mut reads = Vec::new();
        let mut held = Vec::new();
        let mut any = false;
        for bucket in 0..crate::sec_filings::BUCKETS {
            let (filers_at, filer_rows) =
                crate::sec_filings::read_filers_held(analysis, bucket).expect("filers");
            let (filings_at, filings) =
                crate::sec_filings::read_filings_held(analysis, bucket).expect("filings");
            any |= filers_at.is_some() || filings_at.is_some();
            reads.extend(filer_rows);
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
                held.push((
                    filing.cik,
                    known,
                    filing.first_seen_ns,
                    SecFiling {
                        day,
                        accession: filing.accession,
                        text,
                    },
                ));
            }
        }
        if !any {
            return None;
        }
        let mut out = SecBook::default();
        for read in &reads {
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
        for (cik, known, first_seen, filing) in &held {
            if *known > clock.cutoff_ns || *first_seen > clock.cutoff_ns {
                continue;
            }
            if !(from_day..=clock.as_of).contains(&filing.day) {
                continue;
            }
            out.filings.entry(*cik).or_default().push(filing.clone());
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
        Some(out)
    }

    fn sec_filing(
        cik: i64,
        accession: &str,
        form: &str,
        items: Option<&str>,
        accepted: Option<i64>,
        first_seen: i64,
    ) -> crate::sec_filings::FilingRow {
        crate::sec_filings::FilingRow {
            cik,
            accession: accession.into(),
            form: form.into(),
            filing_date: date32(naive("2026-10-27")),
            report_date: None,
            accepted_at_ns: accepted,
            primary_document: Some("doc.htm".into()),
            primary_doc_description: Some(form.into()),
            items: items.map(str::to_owned),
            size: Some(1_000),
            is_xbrl: Some(false),
            is_inline_xbrl: Some(false),
            first_seen_ns: first_seen,
            last_seen_ns: first_seen,
            collected_at_ns: first_seen,
        }
    }

    fn sec_read(cik: i64, read_at_ns: i64, tickers: &[&str]) -> crate::sec_filings::FilerRow {
        crate::sec_filings::FilerRow {
            cik,
            read_at_ns,
            name: Some("test".into()),
            sic: Some("7372".into()),
            sic_description: None,
            entity_type: Some("operating".into()),
            category: None,
            fiscal_year_end: None,
            state_of_incorporation: None,
            tickers: tickers.iter().map(|t| (*t).to_owned()).collect(),
            exchanges: vec!["Nasdaq".into()],
            recent_count: 10,
            pages: 0,
            pages_read: 0,
            covered_from: Some(date32(naive("2025-01-02"))),
            history_complete: true,
            collected_at_ns: read_at_ns,
        }
    }

    /// The US store decodes a bucket once per generation and builds the book once per cutoff
    /// signature; every book equals the whole read's at every cutoff, and a moved bucket decodes
    /// that bucket alone — the filings before the window are never built, and still absent.
    #[test]
    fn the_sec_store_is_kept_per_bucket_and_answers_as_a_whole_read() {
        use crate::sec_filings::{bucket_of, commit};
        let lake = lake("sec");
        let analysis = lake.0.as_path();
        let (msft, nvda) = (789_019_i64, 1_045_810_i64);
        assert_ne!(bucket_of(msft), bucket_of(nvda));
        commit(
            analysis,
            bucket_of(msft),
            vec![
                sec_filing(
                    msft,
                    "0000789019-26-000001",
                    "8-K",
                    Some("3.02"),
                    Some(at("2026-10-27", 14)),
                    at("2026-10-27", 15),
                ),
                // Before the window: dropped unbuilt, as the whole read drops it.
                sec_filing(
                    msft,
                    "0000789019-26-000002",
                    "8-K",
                    Some("3.02"),
                    Some(at("2026-06-01", 14)),
                    at("2026-06-01", 15),
                ),
                // No acceptance stated: known at its first sighting.
                sec_filing(
                    msft,
                    "0000789019-26-000003",
                    "424B5",
                    None,
                    None,
                    at("2026-10-28", 16),
                ),
                sec_filing(
                    msft,
                    "0000789019-26-000004",
                    "10-Q",
                    None,
                    Some(at("2026-10-27", 20)),
                    at("2026-10-27", 21),
                ),
            ],
            vec![
                sec_read(msft, at("2026-10-20", 10), &["MSFT"]),
                sec_read(msft, at("2026-10-28", 10), &["MSFT", "MSFTW"]),
            ],
            at("2026-10-28", 10),
        )
        .expect("commit msft");
        commit(
            analysis,
            bucket_of(nvda),
            vec![sec_filing(
                nvda,
                "0001045810-26-000001",
                "8-K",
                Some("3.03"),
                Some(at("2026-10-26", 13)),
                at("2026-10-26", 14),
            )],
            vec![sec_read(nvda, at("2026-10-27", 10), &["NVDA"])],
            at("2026-10-27", 10),
        )
        .expect("commit nvda");
        let now = at("2026-10-29", 20);
        let today = clock("2026-10-29", now);
        let from_day = today.as_of - 45;

        let before = decodes();
        let first = read_sec_shared(analysis, today, from_day)
            .expect("read")
            .expect("collected");
        let buckets = crate::sec_filings::BUCKETS as usize;
        assert_eq!(decodes().1 - before.1, buckets, "every bucket decoded once");
        let again = read_sec_shared(analysis, clock("2026-10-29", now + 1), from_day)
            .expect("read")
            .expect("collected");
        assert!(
            Arc::ptr_eq(&first, &again),
            "no stamp passed: the kept book"
        );
        assert_eq!(decodes().1 - before.1, buckets, "nothing decoded again");
        assert_eq!(
            Some((*first).clone()),
            sec_as_read_whole(analysis, today, from_day)
        );
        assert_eq!(first.cik_of.get("MSFTW"), Some(&msft));

        for (as_of, cutoff) in [
            ("2026-10-29", at("2026-10-26", 13)),
            ("2026-10-29", at("2026-10-26", 14)),
            ("2026-10-29", at("2026-10-27", 14)),
            ("2026-10-29", at("2026-10-27", 15)),
            ("2026-10-29", at("2026-10-28", 9)),
            ("2026-10-29", at("2026-10-28", 10)),
            ("2026-10-29", at("2026-10-28", 16)),
            ("2026-10-29", now),
        ] {
            let clock = clock(as_of, cutoff);
            let whole = sec_as_read_whole(analysis, clock, from_day);
            let shared = read_sec_shared(analysis, clock, from_day).expect("read");
            assert_eq!(shared.map(|b| (*b).clone()), whole, "{as_of} {cutoff}");
            assert_eq!(read_sec(analysis, clock, from_day).expect("read"), whole);
        }
        assert_eq!(
            decodes().1 - before.1,
            buckets,
            "the cutoffs decode nothing"
        );

        // An earlier as-of date reaches before the kept floor: every bucket decodes again from
        // its window, as the store always did, and answers as the whole read.
        let earlier = clock("2026-10-27", at("2026-10-27", 23));
        let earlier_from = earlier.as_of - 45;
        let shared = read_sec_shared(analysis, earlier, earlier_from).expect("read");
        assert_eq!(
            shared.map(|b| (*b).clone()),
            sec_as_read_whole(analysis, earlier, earlier_from)
        );
        assert_eq!(
            decodes().1 - before.1,
            2 * buckets,
            "decoded again from the earlier floor"
        );

        // NVDA's bucket moves: it alone decodes again, and the new filing is read.
        commit(
            analysis,
            bucket_of(nvda),
            vec![sec_filing(
                nvda,
                "0001045810-26-000002",
                "8-K",
                Some("3.02"),
                Some(at("2026-10-29", 13)),
                at("2026-10-29", 14),
            )],
            vec![],
            at("2026-10-29", 14),
        )
        .expect("commit nvda again");
        let moved = read_sec_shared(analysis, today, from_day)
            .expect("read")
            .expect("collected");
        assert_eq!(
            decodes().1 - before.1,
            2 * buckets + 1,
            "NVDA's bucket alone decoded again"
        );
        assert_eq!(moved.of(Some(nvda), from_day).count(), 2);
        assert_eq!(
            Some((*moved).clone()),
            sec_as_read_whole(analysis, today, from_day)
        );
    }
}
