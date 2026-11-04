//! `ui.instrument_chart.v1` — one instrument's committed daily bars from the
//! lake (`plan/UI.md` §19).
//!
//! Source: `data/lake/canonical/bars/market=<M>/tf=D1/period=YYYY-MM`, read
//! through the committed-generation reader (`CURRENT` → manifest → sha256-
//! verified files; `stock_stream::pipeline::read_committed_bars`). A month
//! whose files did not verify, or that cannot be read, is named — its bars
//! are missing and the answer says so, never a short series passed off as a
//! whole one. Instrument ids are the lake's raw tickers (`id-scheme:raw`,
//! the deployment generator's rule), so the venue symbol is the id.
//!
//! A `D1` row is a completed session (the writers commit a day only after it
//! completed — `stock-migrate` `INCOMPLETE_SESSION`), labelled at the
//! session's regular open; its day is the market-local date of that label.
//! Of several revisions of one day the highest is taken (a correction is a
//! new revision). Prices and turnover are decimal strings. After the
//! committed bars the first page may end with the forming daily bar of the
//! session not committed yet ("The forming daily bar", below). Weekly (`W1`) and
//! monthly (`MN1`) bars are the served daily bars rolled up per ISO
//! week / month ([`ROLLUP_RULE`]; each bar says how many sessions it holds and
//! its last trade date, and a period that has not ended — or holds the forming
//! daily bar — is `forming_last`).
//!
//! # Price basis (`price_basis`, `factor_revision`, `applied_actions`, `cuts`)
//!
//! The lake's `D1` holds exchange prints beside migrated provider-adjusted
//! history (`stock_lake::price_basis`); stitched as stored they show cliffs on
//! split dates and at the source seams (2026-10-10 research,
//! `docs/research/2026-10-10-split-price-anomaly.md`). A daily-grain answer
//! (`D1`, `W1`, `MN1`, the drawer's mini chart) is therefore the lane's
//! **DAT-13 view** (`stock_analysis::price_basis::view`, policy
//! `BACK_ADJUSTED`, no extra decimals) as of the request on the `DELIVERY`
//! clock — built once per request (`chart_basis`) over every stored daily bar
//! of the lane (so it is anchored on the lane's last bar whichever page is
//! asked for — "Paging", below) from the market's
//! corporate-action ledger and the months' migration lineage
//! (`price_basis::BasisCache`, read once per committed generation), each bar's
//! receipt day and the sessions the months hold — the view the analysis
//! producer, the S04 grade and `edge_stats` read:
//!
//! * `BACK_ADJUSTED` — a ledger row reaches the lane: every price is on the
//!   basis of the last bar (a back-adjusted price rounds half-even to the
//!   tick), volume divided by the same multiplier, turnover unchanged (at the
//!   view's scale). The weekly / monthly bars roll up those bars.
//!   `factor_revision` names the factors used and `applied_actions[]` lists
//!   each one that moved a bar.
//! * `RAW_NO_ACTION` — no ledger row reaches the lane: the stored rows as
//!   they are (with no action there is nothing to apply and nothing to undo).
//! * `UNREADABLE` — the ledger, the lineage or the view could not be read:
//!   the stored rows as they are, and `price_basis.blank_reason` says why —
//!   never a silent fallback.
//!
//! `cuts[]` lists every place the view still cuts (the first bar after it and
//! why: `ACTION_WITHOUT_FACTOR`, `UNKNOWN_BASIS`, `UNEXPLAINED_BREAK`,
//! `FACTOR_OUT_OF_RANGE`, `VERIFIED_DATA_ERROR`) — for a `RAW_NO_ACTION` lane
//! the KR MEA-16 price breaks of the stored rows.
//!
//! `break_marks[]` (owner decision 2026-10-10) lists the large one-day moves the
//! view does **not** cut, and the checked ones it does: `PENDING_VERIFICATION`
//! (a US close ratio below 0.56 or above 1.79 that no factor explains and no
//! fact-checked verdict covers yet — the desk draws `검증 대기` there; the
//! series is continuous), `VERIFIED_REAL_MOVE`, `VERIFIED_DATA_ERROR` (also in
//! `cuts[]`) and `ACTION_NOT_IN_LEDGER` (the check found a corporate action the
//! ledger has no factor for). A checked mark carries its verdict
//! (`break_verdicts.v1`: verdict, evidence URL, kind and summary, confidence,
//! checker, check time) for the hover. Display only — the marks are the
//! view's own (`stock_data::adjust::view` "Remaining breaks"); the desk adds no
//! judgement. On a `BACK_ADJUSTED` answer the drawn overlays read
//! only the bars after the last cut (the analysis producer's rule,
//! `stock_analysis::compute`, "Series break"; `price_basis.overlay_from`);
//! before it their points are null. A `RAW_NO_ACTION` answer's overlays are
//! the ones it always had. Intraday answers carry the same fields, on the
//! same view, session by session ("Price basis of the minutes", below).
//!
//! # The month index ([`D1Index`])
//!
//! A month partition holds every instrument of its market, so it is verified
//! and decoded **once per committed generation** — keyed by (market, month,
//! the generation `CURRENT` names) — into compact rows grouped by instrument
//! that every instrument's request shares. A request reads only the months'
//! `CURRENT` (a few bytes each) and assembles the series from the index; a
//! month whose `CURRENT` moved is not served from its older generation. The
//! index is warmed in the background when `serve` starts (never blocking the
//! start or another route) and again whenever a request meets a month that
//! is not warm. A request loads at most [`SYNC_MONTHS`] cold month itself; a
//! month it does not load is `pending` and the answer says so
//! (`completeness: PARTIAL`, or `NOT_READY` with `rows: null` when no bar of
//! the window is warm) — the desk asks again shortly. A daily-grain answer
//! (and an intraday answer's price basis) reads every month of the lane, so
//! every cold month counts as pending until the warmer has read it.
//!
//! # Intraday (`tf=M5` · `tf=M1`)
//!
//! `bars/market=<M>/tf=M5|M1/date=YYYY-MM-DD[/bucket=NN]` — the day grain
//! `stock_domain::lake::bars_partition` gives an intraday timeframe (a
//! month-grained `period=YYYY-MM` directory is read the same way). Committed
//! partitions are read newest first, through the same committed-generation
//! reader, decoded once per generation into a bounded [`IntradayCache`], until
//! the page and the overlays' warm-up are held. A row is `[trade_date,
//! local_time, open, high, low, close, volume, turnover, quality]`
//! ([`INTRADAY_COLUMNS`]) — the market-local day and minute of the bar's label
//! (its interval start). No partition yet is `200` with `rows: null` and
//! "분봉 적재 전"; `timeframes[]` marks `M5` / `M1` available only when a
//! committed partition exists.
//!
//! # Paging (`before`, `has_older`, `older_cursor`)
//!
//! Every chart answer pages back the same way: `before=<Unix seconds>` asks
//! for the `limit` bars that start before it, `row_ts[]` is each served bar's
//! start, `older_cursor` the `before` of the next page (the first served
//! bar's `row_ts`), `has_older` whether there is one, and `before` echoes the
//! request's cursor (`null` on the first page).
//!
//! **Daily grains** (`D1`, `W1`, `MN1`): every page is a slice of the one view
//! of the whole stored lane (module notes, "Price basis") — the first page
//! (no `before`) the newest `limit` bars, an older page the `limit` bars that
//! start before the cursor (a weekly / monthly bar starts at its first
//! session's label) — never a page re-based on its own last bar: every page
//! of one instant names the same `factor_revision`, and its rows are the ones
//! one long answer gives. A page lists the `cuts[]` and `break_marks[]` that
//! fall on its bars' sessions, and as `applied_actions[]` the factors that
//! moved one of them (ex-date after its first session); `overlay_from` is the
//! view's own. The drawn per-row values (moving averages, Bollinger, EMA, RSI,
//! MACD, change) read every bar of the lane before each point (from the
//! view's last cut): the bars before the page are read but not returned, so a
//! page's values are the long answer's at the same bars, and a page whose
//! bars all lie before the last cut draws none. The single-set overlays
//! (zones, swings, structure, patterns, volume profile, 52-week range) read
//! the window a daily request always gave them — the months, newest first
//! from the page's last bar, that hold [`MAX_BARS`] daily bars (a roll-up:
//! every month) — and the instrument's own `edge_stats` are on the page that
//! ends at the lane's last bar only (an older page says so). The month index
//! holds every month, so a page reads no partition again. `has_older` = bars
//! before the page, or older months still being decoded (the page then says
//! `PARTIAL`); a cursor at or before the first bar answers no bar and
//! `has_older: false`. Weekly and monthly bars page like the daily ones
//! (`limit` keeps its meaning: about 870 weeks exceed one page of 731).
//!
//! **Intraday**: the first page (no `before`) is the newest `limit` bars,
//! read from at most the newest `INTRADAY_PARTITIONS` trading days; an older
//! page is the `limit` bars that start before the cursor — the trading days up to the
//! cursor's (a minute's partition is its market-local trading day), the
//! extended-session and live minutes filtered the same way — so the pages of
//! one instrument join without a bar twice or a gap across the day partitions
//! (`M5` too: a cursor is a window start). An older page reads every
//! partition the cache holds, but at most `INTRADAY_COLD_PER_PAGE` trading days
//! it must still verify and decode (about a million KR rows each). Every
//! answer says `has_older` — bars before the served ones were read (the
//! overlays' warm-up), or older trading days are left — and `older_cursor`,
//! the `before` of the next page: the first served bar's `row_ts`, or, when
//! the cold budget ran out before a bar of the instrument, the start of the
//! oldest day read (the page is then empty and the next one moves on). The
//! cursor always moves back.
//!
//! # Price basis of the minutes (`price_basis`, `cuts[].row_ts`)
//!
//! An intraday answer is on the lane's daily view (module notes, "Price
//! basis" — the daily chart's own: the same lane of completed daily bars, the
//! same instant, the same `factor_revision`), put on the minutes per session
//! (`intraday_basis`): each minute of a session is multiplied by the factor
//! the view applies to that session — the product of the knowable factors
//! whose ex-date lies after it up to the view's last daily bar — volume
//! divided by it, turnover as traded, at the minute's own scale (half-even),
//! before the five-minute grouping. The lake's minutes are exchange prints:
//! on a session whose daily bar is a migrated provider history the factor is
//! the view's multiplier over the `RAW` policy's (the kernel's `1 / baked`),
//! never the daily multiplier, which would leave the provider's adjustment
//! out. A session without a daily bar takes its neighbours' factor when they
//! agree. So a minute series across a split has no cliff, and the minutes of
//! the view's last session and after it — today's, the live cache's — are the
//! prints themselves (they are on the basis the view adjusts onto; nothing is
//! ever carried forward). Where the view has no factor the minutes are not
//! joined, and `cuts[]` names it at the first minute after it (`row_ts` = its
//! start, beside its `trade_date`): every cut of the daily view, the ex-session
//! of an action without a factor (where the prints re-base), a session whose
//! factor cannot be made (`UNKNOWN_BASIS`, cut from both neighbours, its
//! minutes as stored) and — the runner's `H1` rule — the first session from
//! an ex-date (else record date) past the view's last daily bar of an action
//! that re-bases the lane (`EX_DATE_AFTER_DAILY_VIEW`: the minutes before it
//! stay on the view's basis, the ones from it are the prints; it joins once
//! that day's daily bar is committed). A page lists the cuts that fall on its
//! bars; on a `BACK_ADJUSTED` answer the overlays start after the last cut
//! any known minute reaches (`price_basis.overlay_from`), and
//! `applied_actions[]` are the factors that moved a served bar. A lane no
//! ledger row reaches keeps its stored minutes and overlays (`RAW_NO_ACTION`,
//! `cuts[]` = the stored daily rows' breaks); a daily view that cannot be read
//! — or a month index still warming — keeps them too and says why
//! (`UNREADABLE`).
//!
//! # The live cache and the extended sessions (`ext`, `sessions[]`)
//!
//! With `ext=1` an intraday answer takes the extended-session minutes the
//! provider backfill stores apart (`bars_ext/market=<M>/tf=<tf>/date=…`,
//! `stock_domain::lake::bars_ext_partition` — never in `bars`, whose minutes
//! every reader takes as the regular session), then the ones the collector's
//! REST tape wrote today (`bars_rest_ext`, inside the collector's window
//! only — a clamped span is not covered and shows no bar), over the trading
//! days the regular read covered, a row's session its start's
//! (`stock_data::volume_basis::extended_session_of`). Every answer also takes
//! the minutes of the collector's live cache
//! (`<runtime-state>/live_view.v2.sqlite`, `stock_stream::live`) — the
//! instrument's minutes the collector fetched while someone looked at it:
//! today's, and with `ext=1` every extended session's (KR NXT pre/after, US
//! day/pre/after). A minute the lake holds — in either dataset — is the
//! lake's; the cache fills only what the lake does not. Between them the
//! collector's REST minute tape of the regular session (`bars_rest`, stock-stream
//! `tape` — the minutes of an instrument the desk showed or searched, 정민님
//! decision ⑩) fills what `bars` does not hold (`rest_rows`). Every row is
//! labelled: `sessions[]` (`DAY`/`PRE`/`REGULAR`/`AFTER`, [`SESSION_RULE`]),
//! `row_sources[]` (`LAKE`/`LAKE_REST`/`LIVE`), `row_ts[]` (the bar's start, Unix seconds
//! — a US day-market minute's `trade_date` is the next day's, so the date and
//! time columns alone do not order the rows) and `forming_last` (the newest
//! minute is still forming).
//! Forming candles remain visible but do not enter the overlays. The daily
//! bars stay the regular session's (`ext` is ignored there).
//!
//! # The forming daily bar (`forming_daily`, [`FORMING_RULE`])
//!
//! A session's daily bar is committed after it ends (the next morning for KR),
//! so the first page of a daily-grain answer (`D1`, `W1`, `MN1`, the drawer's
//! mini chart) ends with the session the lane does not hold yet: the newest
//! minute day after the last committed bar, through today (market-local; at
//! most [`FORMING_LOOKBACK_DAYS`] such days are looked at), that holds the
//! instrument's regular-session minutes — read as an intraday answer reads them
//! (`bars`, then `bars_rest`, then the live cache's `REGULAR` minutes; a minute
//! held stays) and summed into one bar: first open, extremes, last close,
//! volume and turnover summed (none when a minute has none), first non-`HEALTHY`
//! quality, labelled at the session's regular open, at the lane's scale when it
//! fits exactly. It shows during the session and after the close until that
//! day's daily bar is committed — then the committed bar alone, never both. It
//! is the prints, which are the basis the view adjusts onto ("Price basis of the
//! minutes"), so it is appended only on that basis: not with the view
//! `UNREADABLE`, nor on or after an ex-date (else record date) past the view's
//! last bar (`EX_DATE_AFTER_DAILY_VIEW`, the cut in `forming_daily.cut`) — past
//! that bar the multiple is one, so `UNKNOWN_BASIS` does not arise there. A
//! month still decoding, a minute folder or partition of the day that did not
//! read, or no minute leaves it out too; `forming_daily` always says which
//! (`state`, `reason`, `text`) and what it holds (minutes, first and last
//! minute, whether the first is the regular open, minutes per source, older
//! uncommitted minute days left out). The bar is `forming_last`,
//! `row_complete: false` and in `row_sources[]` its minutes' sources by the
//! five-minute rule (`LIVE` / `LAKE_REST` / `LAKE`; a committed row is `LAKE`);
//! a weekly / monthly bar that holds it is `forming_last` too. Like every
//! forming candle it enters no overlay, statistic or gate: the view, the setup
//! kernels' volume, the lake's gates and the CVD sessions read the committed
//! bars, and the CVD pane marks it `FORMING`.
//!
//! # Overlays (`overlays`, [`OVERLAY_RULE`])
//!
//! The chart route adds drawn values computed from the very bars it serves
//! (and the assembled bars before them as warm-up), each point from bars up
//! to and including its own: simple moving averages 5 · 20 · 60 · 120 and
//! Bollinger 20 ± 2σ (`stock_data::indicators`, the functions the Python
//! analysis producer mirrors), the change from the previous close, a
//! volume-by-price distribution of the latest 120 bars (volume spread evenly
//! over each bar's low–high, as `overhead_supply` imputes it; 24 display
//! bins), confirmed swing pivots and the nearest swing support / resistance
//! (`stock_data::structure::detect_swings`, default parameters — the analysis
//! producer's rule), the support/resistance zone list built on those same
//! pivots (`stock_data::structure::zones` — boxes with birth, confirmation,
//! touches and ACTIVE/BROKEN/FLIPPED, the nearest three per side; [`zones_value`]
//! is the one wire form, shared with the scenario read model), the
//! observe-only market-structure evidence (`structure` — DAT-25
//! `stock_data::structure::market_structure`: BOS/CHoCH, liquidity sweeps,
//! non-backpaint trendline breaks, equal highs/lows, live order blocks and
//! fair-value gaps incl. completed ISO weeks on a daily chart, and which of
//! them sit at which zone, in a list beside the zones — never inside them),
//! the MEA-16 conditional outcome frequencies (`edge_stats`, daily only —
//! [`edge`]: this instrument's own history computed on request, the market
//! cross-section from the committed `edge_stats.v1`, and which event group each
//! listed zone's next retest falls in; observe-only, a rate never without its
//! sample size and interval — the instrument's own statistics on its
//! corporate-action price basis, the cross-section's: [`edge`] module doc),
//! and the 52-week range with the last close's position
//! (daily only). A value a window cannot yet give is `null`; an overlay that
//! cannot be computed says why. They are chart geometry for the desk, not a
//! signal, score or verdict. The P-01 drawer's mini chart ([`read`]) carries
//! none.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_data::adjust::{
    AdjustedSeries, BarBasis, BreakVerdictKind, CutReason, FlagReason, PRICE_POLICY_RULE,
    PriceBasis, PricePolicy, Ratio, ResolveConfig, SeriesBar, SeriesCut, adjust_series,
};
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::session::local_minute;
use stock_data::calendar::{local_datetime, market_tz};
use stock_data::indicators::{bollinger_bands, sma, wilder_atr};
use stock_data::structure::fvg::{Bias, GapFrame};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels};
use stock_data::structure::level_map::ZoneRole;
use stock_data::structure::market_structure::{
    BlockState, STRUCTURE_RULE, build_market_structure, structure_zone_evidence,
};
use stock_data::structure::zones::{ZONE_RULE, Zone, ZoneSet, build_zones};
use stock_data::structure::{SwingKind, SwingParams, detect_swings, nearest_swing_levels};
use stock_data::volume_basis::{
    KIS_REST_SOURCE_ID, MinuteSession, VolumeBasis, effective_bar_quality, extended_session_of,
    kis_kr_division_basis, kis_minute_quality, volume_basis,
};
use stock_domain::lake::BARS_EXT_DATASET;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_lake::d1_session::SessionReport;
use stock_lake::layout;
use stock_lake::schema::{BARS_REST_DATASET, BARS_REST_EXT_DATASET};
use stock_stream::live::DisplaySession;
use stock_stream::live::session::{kr_division, session_at};
use stock_stream::pipeline::{
    BARS_DATASET, BarRow, GenerationFiles, read_committed_bars_in, read_committed_bars_one,
};

use super::flow_intraday::FlowLake;
use super::{Instrument, InstrumentReads};

pub(crate) mod cvd;
mod daily_rows;
pub use daily_rows::{held_census, months_of, share as share_months};
pub(crate) mod edge;
pub(crate) mod ema;
mod intraday_basis;
pub(crate) mod news_late;
pub(crate) mod oscillators;
pub(crate) mod patterns;
pub(crate) mod setups;
pub(crate) mod vwap;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::runtime::read::decimal;
use crate::surface_http::runtime::{Answer, Refused, local_date};
use edge::{EdgeBasis, EdgeInput};

/// Bars a request gets by default (about three years of KR sessions — the
/// legacy chart's 731).
pub const DEFAULT_BARS: usize = 731;
/// The most bars one request may ask for.
pub const MAX_BARS: usize = 1_000;
/// Cold months a request verifies and decodes itself (the newest month moves
/// with every daily commit; the rest are the background warmer's).
pub const SYNC_MONTHS: usize = 1;
/// Months a last-bar setup verdict reads, newest first, each decoded before the verdict
/// ([`assemble_window`]): the kernel's window is at most 310 bars to the judged bar (60 at least),
/// and 18 months hold about 370 sessions. 11-02: with [`SYNC_MONTHS`] a cold index (every AI
/// bundle's, the report worker's first) judged one month — `BARS_SHORT_FOR_SETUP:20/60` on every
/// KR name, `22/60` on every US one, while the lake held two years.
pub const VERDICT_MONTHS: usize = 18;
/// How long a verdict's read waits for a month another reader is decoding.
const WAIT_LOADING: Duration = Duration::from_secs(120);
/// A month that could not be read is tried again after this long (or at once
/// when its generation moves).
const RETRY_FAILED: Duration = Duration::from_secs(30);
/// The lake root below the repository.
const LAKE_ROOT: &str = "data/lake/canonical";
/// The two markets the index warms.
const MARKETS: [&str; 2] = ["KR", "US"];

/// The columns of `rows[]`, in order.
pub const COLUMNS: [&str; 8] = [
    "trade_date",
    "open",
    "high",
    "low",
    "close",
    "volume",
    "turnover",
    "quality",
];

/// The columns of an intraday answer's `rows[]`, in order.
pub const INTRADAY_COLUMNS: [&str; 9] = [
    "trade_date",
    "local_time",
    "open",
    "high",
    "low",
    "close",
    "volume",
    "turnover",
    "quality",
];

/// A timeframe the chart route serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tf {
    /// Completed daily bars.
    D1,
    /// Five-minute bars.
    M5,
    /// One-minute bars.
    M1,
    /// Weekly bars rolled up from the completed daily bars ([`ROLLUP_RULE`]).
    W1,
    /// Monthly bars rolled up from the completed daily bars.
    MN1,
}

impl Tf {
    /// The lake / wire code.
    pub const fn code(self) -> &'static str {
        match self {
            Tf::D1 => "D1",
            Tf::M5 => "M5",
            Tf::M1 => "M1",
            Tf::W1 => "W1",
            Tf::MN1 => "MN1",
        }
    }
}

/// `tf` of a request: `D1` (default), `W1`, `MN1`, `M5` or `M1` (`422`
/// otherwise).
pub fn check_tf(tf: Option<&str>) -> Result<Tf, Refused> {
    match tf {
        None | Some("D1") => Ok(Tf::D1),
        Some("W1") => Ok(Tf::W1),
        Some("MN1") => Ok(Tf::MN1),
        Some("M5") => Ok(Tf::M5),
        Some("M1") => Ok(Tf::M1),
        Some(other) => Err(Refused::Invalid(
            "INVALID_TF",
            format!("tf {other} — 이 조회 모델은 D1·W1·MN1·M5·M1 만"),
        )),
    }
}

/// How weekly and monthly bars are made (`rollup_rule` of a `W1`/`MN1` answer).
pub const ROLLUP_RULE: &str = "완료 일봉(과 그 뒤 진행 중 일봉 — forming_daily)을 묶음 — 주봉 = 같은 ISO 주(월요일 시작, 시장 현지 거래일), 월봉 = 같은 달. \
시가 = 첫 세션 시가, 고가 = 최고, 저가 = 최저, 종가 = 마지막 세션 종가, 거래량·거래대금 = 합(거래대금 없는 세션이 있으면 없음), \
품질 = 첫 비정상 세션 품질. 봉 날짜 = 그 기간의 첫 거래일, bar_last_trade_date = 마지막 거래일, bar_sessions = 묶인 세션 수. \
기간이 아직 끝나지 않았거나 진행 중 일봉을 담은 마지막 봉은 forming_last";

/// `limit` of a request: 1..=[`MAX_BARS`], default [`DEFAULT_BARS`].
pub fn parse_limit(limit: Option<&str>) -> Result<usize, Refused> {
    match limit {
        None => Ok(DEFAULT_BARS),
        Some(text) => text
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_BARS).contains(n))
            .ok_or_else(|| Refused::Invalid("INVALID_LIMIT", format!("limit 은 1–{MAX_BARS}"))),
    }
}

/// One decoded bar (raw ticks — decimal strings are made when a request is
/// answered).
#[derive(Clone, Copy, Debug)]
struct Row {
    ts_ns: i64,
    open: i64,
    high: i64,
    low: i64,
    close: i64,
    volume: i64,
    /// Turnover at the price scale; [`NO_TURNOVER`] when the row has none
    /// (a sentinel instead of `Option<i64>`: 72 bytes a row, not 80; a daily
    /// month keeps its rows coded, [`code_row`]).
    turnover_raw: i64,
    available_ns: i64,
    revision: u32,
    scale: u8,
    /// Index into [`Month::qualities`].
    quality: u16,
    /// Index into [`Month::sources`] (the row's `source_id` — what the price
    /// basis tells migrated history from a raw print by); [`NO_SOURCE`] when
    /// the month names more sources than a byte counts, or the row is not a
    /// lake row. The byte sits in the padding: a row stays 72 bytes.
    source: u8,
}

/// [`Row::turnover_raw`] of a row without turnover (a turnover is never negative).
const NO_TURNOVER: i64 = i64::MIN;

/// [`Row::source`] of a row whose source the month cannot name: its price
/// basis is unknown (`stock_analysis::price_basis` reads it as a cut).
const NO_SOURCE: u8 = u8::MAX;

// A decoded row (what `Month::of` yields; a daily month keeps them coded).
const _: () = assert!(std::mem::size_of::<Row>() == 72);

impl Row {
    fn turnover(&self) -> Option<i64> {
        (self.turnover_raw != NO_TURNOVER).then_some(self.turnover_raw)
    }
}

/// A daily month's rows as a [`Month`] keeps them ([`Stored::Coded`]): each row against the row
/// before it — the difference of every value, zigzag LEB128 varints — after a header byte, every
/// [`CODED_STRIDE`]th row against nothing (a checkpoint, so a row is read back from the checkpoint
/// before it). Lossless for every value a [`Row`] holds (differences wrap). 2026-11-03: the month
/// index held both markets' daily bars at 48 bytes a row (`Packed`, 20.3 M rows, 982 MB — the
/// largest named holder of a 5.2 GB desk heap that pages out); a daily row codes to about half
/// that (the test `coded_rows_read_back_as_the_rows_decoded`).
const CODED_STRIDE: usize = 32;

/// [`code_row`] header bits.
const CODED_WHOLE_SECONDS: u8 = 1;
const CODED_TURNOVER: u8 = 2;
const CODED_SAME_META: u8 = 4;

/// The row a checkpoint is coded against.
const CODED_ZERO: Row = Row {
    ts_ns: 0,
    open: 0,
    high: 0,
    low: 0,
    close: 0,
    volume: 0,
    turnover_raw: 0,
    available_ns: 0,
    revision: 0,
    scale: 0,
    quality: 0,
    source: 0,
};

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn put_signed(out: &mut Vec<u8>, value: i64) {
    put_varint(out, ((value << 1) ^ (value >> 63)) as u64);
}

fn take_varint(bytes: &[u8], at: &mut usize) -> u64 {
    let mut value = 0_u64;
    let mut shift = 0;
    loop {
        let byte = bytes[*at];
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return value;
        }
        shift += 7;
    }
}

fn take_signed(bytes: &[u8], at: &mut usize) -> i64 {
    let raw = take_varint(bytes, at);
    ((raw >> 1) as i64) ^ -((raw & 1) as i64)
}

const NS_PER_S: i64 = 1_000_000_000;

/// `row` coded against `prev` ([`CODED_STRIDE`]); `available` = its index in the month's table,
/// `prev_available` the previous row's.
fn code_row(out: &mut Vec<u8>, row: &Row, prev: &Row, (available, prev_available): (u64, u64)) {
    let whole = row.ts_ns.rem_euclid(NS_PER_S) == 0;
    let turnover = row.turnover_raw != NO_TURNOVER;
    let same_meta = (row.revision, row.scale, row.quality, row.source)
        == (prev.revision, prev.scale, prev.quality, prev.source);
    let mut header = 0;
    if whole {
        header |= CODED_WHOLE_SECONDS;
    }
    if turnover {
        header |= CODED_TURNOVER;
    }
    if same_meta {
        header |= CODED_SAME_META;
    }
    out.push(header);
    if whole {
        put_signed(
            out,
            (row.ts_ns / NS_PER_S).wrapping_sub(prev.ts_ns.div_euclid(NS_PER_S)),
        );
    } else {
        put_signed(out, row.ts_ns.wrapping_sub(prev.ts_ns));
    }
    put_signed(out, row.close.wrapping_sub(prev.close));
    put_signed(out, row.open.wrapping_sub(row.close));
    put_signed(out, row.high.wrapping_sub(row.close));
    put_signed(out, row.low.wrapping_sub(row.close));
    put_signed(out, row.volume.wrapping_sub(prev.volume));
    if turnover {
        put_signed(out, row.turnover_raw);
    }
    put_signed(out, (available as i64).wrapping_sub(prev_available as i64));
    if !same_meta {
        put_varint(out, u64::from(row.revision));
        put_varint(out, u64::from(row.scale));
        put_varint(out, u64::from(row.quality));
        put_varint(out, u64::from(row.source));
    }
}

/// The row [`code_row`] coded at `at` against `prev` (its availability index too), `at` moved
/// past it.
fn decode_row(
    bytes: &[u8],
    at: &mut usize,
    prev: &Row,
    prev_available: u64,
    available: &[i64],
) -> (Row, u64) {
    let header = bytes[*at];
    *at += 1;
    let ts_ns = if header & CODED_WHOLE_SECONDS != 0 {
        prev.ts_ns
            .div_euclid(NS_PER_S)
            .wrapping_add(take_signed(bytes, at))
            .wrapping_mul(NS_PER_S)
    } else {
        prev.ts_ns.wrapping_add(take_signed(bytes, at))
    };
    let close = prev.close.wrapping_add(take_signed(bytes, at));
    let open = close.wrapping_add(take_signed(bytes, at));
    let high = close.wrapping_add(take_signed(bytes, at));
    let low = close.wrapping_add(take_signed(bytes, at));
    let volume = prev.volume.wrapping_add(take_signed(bytes, at));
    let turnover_raw = if header & CODED_TURNOVER != 0 {
        take_signed(bytes, at)
    } else {
        NO_TURNOVER
    };
    let index = (prev_available as i64).wrapping_add(take_signed(bytes, at)) as u64;
    let (revision, scale, quality, source) = if header & CODED_SAME_META != 0 {
        (prev.revision, prev.scale, prev.quality, prev.source)
    } else {
        (
            take_varint(bytes, at) as u32,
            take_varint(bytes, at) as u8,
            take_varint(bytes, at) as u16,
            take_varint(bytes, at) as u8,
        )
    };
    let row = Row {
        ts_ns,
        open,
        high,
        low,
        close,
        volume,
        turnover_raw,
        available_ns: available[index as usize],
        revision,
        scale,
        quality,
        source,
    };
    (row, index)
}

/// One month partition at one generation, verified and decoded: every
/// instrument's rows in one contiguous slice (time order, one row per bar
/// label — the highest revision), found through `index`.
#[derive(Debug)]
struct Month {
    generation: u64,
    schema: String,
    id_schemes: Vec<String>,
    quarantined: Vec<String>,
    qualities: Vec<String>,
    /// The `source_id`s the rows name ([`Row::source`]).
    sources: Vec<String>,
    /// The session dates (`Date32`) any instrument's bar of the month is on,
    /// ascending — the sessions the board knows without a calendar
    /// (`stock_analysis::price_basis::observed_sessions`).
    sessions: Box<[i32]>,
    /// `instrument → (start, len)` in `rows` — the ids shared by every month ([`shared_id`]).
    index: HashMap<Arc<str>, (u32, u32)>,
    rows: Stored,
    /// What a daily month holds beyond one row per label for the desk's per-symbol history
    /// (`daily_rows`): `None` = the month does not answer for it (an intraday partition, or a
    /// daily month the `D1` rule cut a split session of, or one not read in its writer's order).
    plan: Option<Box<daily_rows::PlanRows>>,
}

/// A month's rows: a daily month coded (held for long — every daily bar of
/// both markets, [`code_row`]), an intraday partition plain (decoded on a cold
/// request and thinned, where packing a million rows costs more than it saves
/// — measured 2026-10-11: cold first page KR M5 3.7 → 4.9 s, US M5 9.0 → 11.3 s
/// packed).
#[derive(Debug)]
enum Stored {
    Plain(Box<[Row]>),
    Coded {
        /// The rows coded one after another ([`code_row`]).
        bytes: Box<[u8]>,
        /// Where every [`CODED_STRIDE`]th row starts in `bytes` (coded against
        /// [`CODED_ZERO`]).
        checkpoints: Box<[u32]>,
        /// The `available_ns` values the rows index, ascending.
        available: Box<[i64]>,
        /// How many rows.
        rows: usize,
    },
}

/// The rows of one instrument in a [`Month`], read back as [`Row`]s.
#[derive(Clone, Debug)]
struct Rows<'a> {
    month: &'a Month,
    /// The rows of a coded month, decoded once ([`Month::of`]); `None` = each read from the
    /// month.
    decoded: Option<Arc<[Row]>>,
    /// Where `decoded` starts among the month's rows.
    base: usize,
    start: usize,
    end: usize,
}

impl<'a> Rows<'a> {
    fn iter(&self) -> Rows<'a> {
        self.clone()
    }
}

impl Rows<'_> {
    /// The month's row `i`.
    fn at(&self, i: usize) -> Row {
        match &self.decoded {
            Some(rows) => rows[i - self.base],
            None => self.month.row(i),
        }
    }
}

impl Iterator for Rows<'_> {
    type Item = Row;

    fn next(&mut self) -> Option<Row> {
        (self.start < self.end).then(|| {
            self.start += 1;
            self.at(self.start - 1)
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.end - self.start;
        (left, Some(left))
    }
}

impl DoubleEndedIterator for Rows<'_> {
    fn next_back(&mut self) -> Option<Row> {
        (self.start < self.end).then(|| {
            self.end -= 1;
            self.at(self.end)
        })
    }
}

impl ExactSizeIterator for Rows<'_> {}

impl Month {
    fn row_count(&self) -> usize {
        match &self.rows {
            Stored::Plain(rows) => rows.len(),
            Stored::Coded { rows, .. } => *rows,
        }
    }

    /// The rows of `symbol` (empty when the partition has none) — a coded month's decoded once.
    fn of(&self, symbol: &str) -> Rows<'_> {
        let (start, len) = self
            .index
            .get(symbol)
            .map_or((0, 0), |&(start, len)| (start as usize, len as usize));
        let decoded = matches!(self.rows, Stored::Coded { .. })
            .then(|| Arc::from(self.rows_in(start, start + len)));
        Rows {
            month: self,
            decoded,
            base: start,
            start,
            end: start + len,
        }
    }

    /// Rows `start..end`, decoded (a coded month: from the checkpoint before `start`, once).
    fn rows_in(&self, start: usize, end: usize) -> Vec<Row> {
        let (bytes, checkpoints, available) = match &self.rows {
            Stored::Plain(rows) => return rows[start..end].to_vec(),
            Stored::Coded {
                bytes,
                checkpoints,
                available,
                ..
            } => (bytes, checkpoints, available),
        };
        let mut out = Vec::with_capacity(end.saturating_sub(start));
        if start >= end {
            return out;
        }
        let mut at = 0;
        let (mut row, mut index) = (CODED_ZERO, 0);
        for i in start / CODED_STRIDE * CODED_STRIDE..end {
            if i % CODED_STRIDE == 0 {
                at = checkpoints[i / CODED_STRIDE] as usize;
                (row, index) = (CODED_ZERO, 0);
            }
            (row, index) = decode_row(bytes, &mut at, &row, index, available);
            if i >= start {
                out.push(row);
            }
        }
        out
    }

    /// Row `i` of `rows`, as decoded.
    fn row(&self, i: usize) -> Row {
        match &self.rows {
            Stored::Plain(rows) => rows[i],
            Stored::Coded { .. } => self.rows_in(i, i + 1)[0],
        }
    }

    /// Bytes the rows take (coded: the rows, the checkpoints, the availability table).
    fn row_bytes(&self) -> usize {
        match &self.rows {
            Stored::Plain(rows) => std::mem::size_of_val(&**rows),
            Stored::Coded {
                bytes,
                checkpoints,
                available,
                ..
            } => {
                std::mem::size_of_val(&**bytes)
                    + std::mem::size_of_val(&**checkpoints)
                    + std::mem::size_of_val(&**available)
            }
        }
    }
}

fn decode(market: &str, month: &str, lake: &Path) -> Result<Option<Month>, String> {
    Ok(decode_partition(
        lake,
        BARS_DATASET,
        &format!("market={market}/tf=D1/{month}"),
        u64::MAX,
        None,
    )?
    .map(|(month, _)| month))
}

/// Verifies and decodes one committed partition (`partition` below the
/// bars-shaped `dataset` — `bars`, or the extended-session minutes'
/// `bars_ext`), refusing a generation of more than `max_rows` rows. Of several
/// revisions of one instrument's bar label the highest is kept (what every
/// answer takes of them), so the month holds one row per bar. `only` = one instrument's rows
/// (an intraday partition — `read_committed_bars_one`: every file verified whole, only the row
/// groups and pages that can hold it decoded), with the [`GenerationFiles`] of the generation
/// `CURRENT` names when the caller read them before (its manifest is not read again); `None` =
/// every row. With `only`, the generation's files come back beside the month (to read another
/// instrument of the generation by); an intraday month carries no id schemes (the minute chart
/// answers `id_schemes: []`, its months are never read for them).
fn decode_partition(
    lake: &Path,
    dataset: &str,
    partition: &str,
    max_rows: u64,
    only: Option<(&str, Option<&GenerationFiles>)>,
) -> Result<Option<(Month, Option<GenerationFiles>)>, String> {
    let (committed, id_schemes, files) = match only {
        Some((instrument, known)) => {
            let Some(one) =
                read_committed_bars_one(lake, dataset, partition, max_rows, instrument, known)
                    .map_err(|e| e.to_string())?
            else {
                return Ok(None);
            };
            let read = Committed {
                generation: one.files.generation(),
                committed_at_ns: one.files.committed_at_ns(),
                schema_version: one.files.schema_version().to_string(),
                rows: one.rows,
                quarantined: one.quarantined,
                sessions: SessionReport::default(),
            };
            (read, Vec::new(), Some(one.files))
        }
        None => {
            let Some(whole) = read_committed_bars_in(lake, dataset, partition, max_rows)
                .map_err(|e| e.to_string())?
            else {
                return Ok(None);
            };
            let id_schemes = whole
                .source_revisions
                .iter()
                .filter_map(|r| r.strip_prefix("id-scheme:"))
                .map(str::to_string)
                .collect();
            let read = Committed {
                generation: whole.generation,
                committed_at_ns: whole.committed_at_ns,
                schema_version: whole.schema_version,
                rows: whole.rows,
                quarantined: whole.quarantined,
                sessions: whole.sessions,
            };
            (read, id_schemes, None)
        }
    };
    let mut qualities: Vec<String> = Vec::new();
    let mut sources: Vec<String> = Vec::new();
    // The session dates a daily month holds (an intraday partition needs none).
    let daily = partition.contains("/tf=D1/");
    // A whole daily month of `bars` also answers the desk's per-symbol history (`daily_rows`).
    let mut plan = (daily && only.is_none() && dataset == BARS_DATASET).then(|| {
        daily_rows::PlanCheck::new(
            partition_market(partition),
            committed.committed_at_ns,
            &committed.sessions,
        )
    });
    let mut labels: HashSet<i64> = HashSet::new();
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut names: Vec<Box<str>> = Vec::new();
    // Each row with its `ingested_at_ns` ([`daily_rows::NO_INGESTED`] = none).
    let mut keyed: Vec<(u32, Row, i64)> = Vec::with_capacity(committed.rows.len());
    for bar in committed.rows {
        let quality = match qualities.iter().position(|q| *q == bar.quality) {
            Some(i) => i,
            None => {
                qualities.push(bar.quality.clone());
                qualities.len() - 1
            }
        };
        let source = match sources.iter().position(|q| *q == bar.source_id) {
            Some(i) => i,
            None => {
                sources.push(bar.source_id.clone());
                sources.len() - 1
            }
        };
        if daily {
            labels.insert(bar.ts_ns);
        }
        let ingested = match plan.as_mut() {
            Some(check) => check.row(&bar, quality, source),
            None => daily_rows::NO_INGESTED,
        };
        let id = match ids.get(&bar.instrument_id) {
            Some(id) => *id,
            None => {
                let id = u32::try_from(names.len()).unwrap_or(u32::MAX);
                names.push(bar.instrument_id.clone().into_boxed_str());
                ids.insert(bar.instrument_id, id);
                id
            }
        };
        keyed.push((
            id,
            Row {
                ts_ns: bar.ts_ns,
                open: bar.open,
                high: bar.high,
                low: bar.low,
                close: bar.close,
                volume: bar.volume,
                turnover_raw: bar.turnover.unwrap_or(NO_TURNOVER),
                available_ns: bar.pit_available_at_ns,
                revision: bar.revision,
                scale: bar.price_scale,
                quality: u16::try_from(quality).unwrap_or(u16::MAX),
                source: u8::try_from(source)
                    .ok()
                    .filter(|index| *index != NO_SOURCE)
                    .unwrap_or(NO_SOURCE),
            },
            ingested,
        ));
    }
    drop(ids);
    let market = market_id(partition_market(partition));
    let mut sessions: Vec<i32> = labels
        .into_iter()
        .map(|label| stock_analysis::price_basis::bar_date(market, label))
        .filter(|day| *day != i32::MIN)
        .collect();
    sessions.sort_unstable();
    sessions.dedup();
    // Instrument, then time, the highest revision first — then one row per label (the lower
    // revisions kept aside for the per-symbol history when the month answers for it).
    keyed.sort_unstable_by(|(a, ra, _), (b, rb, _)| {
        a.cmp(b)
            .then(ra.ts_ns.cmp(&rb.ts_ns))
            .then(rb.revision.cmp(&ra.revision))
    });
    let mut lower: Vec<(u32, Row, i64)> = Vec::new();
    let keep_lower = plan.as_ref().is_some_and(daily_rows::PlanCheck::answers);
    keyed.dedup_by(|(b, rb, ib), (a, ra, _)| {
        let same = a == b && ra.ts_ns == rb.ts_ns;
        if same && keep_lower {
            lower.push((*b, *rb, *ib));
        }
        same
    });
    let mut index: HashMap<Arc<str>, (u32, u32)> = HashMap::with_capacity(names.len());
    let mut ids = MONTH_IDS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut rows: Vec<Row> = Vec::with_capacity(keyed.len());
    let mut ingested: Vec<i64> = Vec::new();
    let mut at = 0usize;
    while at < keyed.len() {
        let id = keyed[at].0;
        let start = rows.len();
        while at < keyed.len() && keyed[at].0 == id {
            rows.push(keyed[at].1);
            if keep_lower {
                ingested.push(keyed[at].2);
            }
            at += 1;
        }
        let len = rows.len() - start;
        if let (Some(name), Ok(start), Ok(len)) = (
            names.get(id as usize),
            u32::try_from(start),
            u32::try_from(len),
        ) {
            index.insert(shared_id(&mut ids, name), (start, len));
        }
    }
    drop(ids);
    drop(keyed);
    let plan = plan
        .filter(daily_rows::PlanCheck::answers)
        .map(|check| Box::new(check.finish(&names, ingested, lower)));
    let rows = if daily {
        code(&rows)
    } else {
        Stored::Plain(rows.into_boxed_slice())
    };
    let month = Month {
        generation: committed.generation,
        schema: committed.schema_version,
        id_schemes,
        quarantined: committed.quarantined,
        qualities,
        sources,
        sessions: sessions.into_boxed_slice(),
        index,
        rows,
        plan,
    };
    Ok(Some((month, files)))
}

/// What [`decode_partition`] decodes of a committed generation (a whole one —
/// `read_committed_bars_in` — or one instrument's rows — `read_committed_bars_one`).
struct Committed {
    generation: u64,
    committed_at_ns: i64,
    schema_version: String,
    rows: Vec<BarRow>,
    quarantined: Vec<String>,
    sessions: SessionReport,
}

/// The instrument ids the months' indexes share: one allocation an id across every month
/// (2026-11-04: 406 months of both markets held ~1.6 M keys, each its own allocation).
static MONTH_IDS: LazyLock<Mutex<HashSet<Arc<str>>>> = LazyLock::new(Mutex::default);

/// `name`, shared through `ids`.
fn shared_id(ids: &mut HashSet<Arc<str>>, name: &str) -> Arc<str> {
    if let Some(shared) = ids.get(name) {
        return Arc::clone(shared);
    }
    let shared: Arc<str> = Arc::from(name);
    ids.insert(Arc::clone(&shared));
    shared
}

/// `rows` coded ([`code_row`]).
fn code(rows: &[Row]) -> Stored {
    let mut available: Vec<i64> = rows.iter().map(|r| r.available_ns).collect();
    available.sort_unstable();
    available.dedup();
    let mut bytes = Vec::with_capacity(rows.len() * 24);
    let mut checkpoints = Vec::with_capacity(rows.len().div_ceil(CODED_STRIDE));
    let (mut prev, mut prev_index) = (CODED_ZERO, 0_u64);
    for (i, row) in rows.iter().enumerate() {
        if i % CODED_STRIDE == 0 {
            // A D1 month codes to a few MB (about 150 k rows).
            checkpoints.push(u32::try_from(bytes.len()).expect("a month codes to under 4 GB"));
            (prev, prev_index) = (CODED_ZERO, 0);
        }
        let index = available
            .binary_search(&row.available_ns)
            .map_or(0, |at| at as u64);
        code_row(&mut bytes, row, &prev, (index, prev_index));
        (prev, prev_index) = (*row, index);
    }
    Stored::Coded {
        bytes: bytes.into_boxed_slice(),
        checkpoints: checkpoints.into_boxed_slice(),
        available: available.into_boxed_slice(),
        rows: rows.len(),
    }
}

/// The market code of a `market=<M>/…` partition (`KR` when it names none).
fn partition_market(partition: &str) -> &str {
    partition
        .strip_prefix("market=")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or("KR")
}

type Key = (&'static str, String);

/// A month that could not be read: `(generation, when, why)`.
type Failure = (Option<u64>, Instant, String);

/// A month's manifest `source_revisions` at one generation (`daily_rows`).
type Manifests = HashMap<Key, (u64, Arc<Vec<String>>)>;

/// The shared month index (see the module notes).
#[derive(Debug, Default)]
pub struct D1Index {
    months: RwLock<HashMap<Key, Arc<Month>>>,
    /// Months that could not be read: `(generation, when, why)`.
    failed: Mutex<HashMap<Key, Failure>>,
    /// Months being decoded right now (a second reader waits for the index).
    loading: Mutex<HashSet<Key>>,
    /// The `source_revisions` of a month's manifest at one generation, read for the per-symbol
    /// history (`daily_rows`) — only the months it asked for.
    manifests: Mutex<Manifests>,
    /// A warmer thread is running, per market.
    warming: [AtomicBool; 2],
    /// Per-name month walks a request made ([`D1Index::find`] — diagnostics and tests: a list
    /// served from the per-name facts book makes none, `analysis::d1_facts`).
    finds: std::sync::atomic::AtomicU64,
}

/// What a request's scan of the index found.
struct Found {
    months: Vec<(String, Arc<Month>)>,
    pending: Vec<String>,
    unread: Vec<String>,
}

fn market_key(market: &str) -> &'static str {
    if market == "US" { "US" } else { "KR" }
}

impl D1Index {
    /// Per-name month walks requests made so far ([`D1Index::find`]).
    pub fn finds(&self) -> u64 {
        self.finds.load(Ordering::Acquire)
    }

    /// Rows held (diagnostics and tests).
    pub fn rows(&self) -> usize {
        self.months
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(|m| m.row_count())
            .sum()
    }

    /// Bytes the held rows take (coded rows and their checkpoints, intraday rows plain, the
    /// availability tables; map and key overhead aside).
    pub fn row_bytes(&self) -> usize {
        self.months
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(|m| m.row_bytes())
            .sum()
    }

    /// Months held.
    pub fn len(&self) -> usize {
        self.months
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn cached(&self, key: &Key, generation: u64) -> Option<Arc<Month>> {
        self.months
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .filter(|m| m.generation == generation)
            .cloned()
    }

    fn recent_failure(&self, key: &Key, generation: Option<u64>) -> Option<String> {
        let failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        failed
            .get(key)
            .filter(|(g, at, _)| *g == generation && at.elapsed() < RETRY_FAILED)
            .map(|(_, _, why)| why.clone())
    }

    /// Verifies and decodes one month unless another reader is doing it.
    /// `None` = someone else is loading it (or it has no committed generation).
    fn load(&self, lake: &Path, key: &Key, generation: u64) -> Option<Result<Arc<Month>, String>> {
        {
            let mut loading = self.loading.lock().unwrap_or_else(PoisonError::into_inner);
            if !loading.insert(key.clone()) {
                return None;
            }
        }
        let result = decode(key.0, &key.1, lake);
        self.loading
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
        match result {
            Ok(Some(month)) => {
                let month = Arc::new(month);
                // A generation read under a racing commit is still one whole
                // generation; it is kept under its own number.
                self.months
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(key.clone(), Arc::clone(&month));
                self.failed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(key);
                (month.generation == generation).then_some(Ok(month))
            }
            Ok(None) => None,
            Err(why) => {
                self.failed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(key.clone(), (Some(generation), Instant::now(), why.clone()));
                Some(Err(why))
            }
        }
    }

    /// Loads every month of `market` not held at its current generation
    /// (newest first), drops the months that are gone, then reads the market's
    /// price basis (ledger and lineage of the months held) into the shared
    /// `BasisCache`.
    pub fn warm(&self, lake: &Path, market: &str) {
        let market = market_key(market);
        let Ok(listing) = scan(lake, market) else {
            return;
        };
        let listed: HashSet<&String> = listing.iter().map(|(m, _)| m).collect();
        self.months
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(mk, month), _| *mk != market || listed.contains(month));
        for (month, generation) in &listing {
            let Some(generation) = generation else {
                continue;
            };
            let key: Key = (market, month.clone());
            if self.cached(&key, *generation).is_some()
                || self.recent_failure(&key, Some(*generation)).is_some()
            {
                continue;
            }
            let _ = self.load(lake, &key, *generation);
        }
        // The price basis every daily answer of the market reads — the ledger and the lineage
        // of the months held, at the generations a request will name — read now, so the
        // market's first request does not (2026-10-11: US 2.0 s + 11.9 s, KR 0.4 s + 2.8 s on
        // the first chart). A read that fails is left to the request, which reads it again and
        // states why.
        let held: Vec<(String, u64)> = listing
            .iter()
            .filter_map(|(month, generation)| {
                let held = self.cached(&(market, month.clone()), (*generation)?)?;
                Some((format!("market={market}/tf=D1/{month}"), held.generation))
            })
            .collect();
        let basis = stock_analysis::price_basis::BasisCache::global();
        let _ = basis.ledger(lake, market_id(market));
        let _ = basis.lineage(lake, &held);
    }

    /// The last `D1` row of `symbol` whose session date (`Date32`) is before
    /// `before`, as stored — the raw print the KRX reference price starts
    /// from (the order preview, `super::order_preview`; the runner's
    /// `price_band` reads its own bars the same way). `Ok(None)` = the months
    /// read hold none; `Err` = the months could not be read now (still
    /// warming, or unreadable), with why.
    pub(crate) fn last_close_before(
        &self,
        lake: &Path,
        market: &str,
        symbol: &str,
        before: i32,
    ) -> Result<Option<(i32, stock_domain::numeric::Fixed)>, String> {
        let market = market_key(market);
        let id = market_id(market);
        let listing =
            scan(lake, market).map_err(|error| format!("일봉 목록을 읽지 못함 — {error}"))?;
        // Two bars reach the session before `before` even when the newest
        // month already holds today's.
        let found = self.find(lake, market, symbol, &listing, 2);
        let mut best: Option<Row> = None;
        for (_, month) in &found.months {
            for row in month.of(symbol) {
                let day = stock_analysis::price_basis::bar_date(id, row.ts_ns);
                if day < before && best.as_ref().is_none_or(|b| row.ts_ns > b.ts_ns) {
                    best = Some(row);
                }
            }
        }
        match best {
            Some(row) => stock_domain::numeric::Fixed::new(row.close, row.scale)
                .map(|close| Some((stock_analysis::price_basis::bar_date(id, row.ts_ns), close)))
                .map_err(|error| format!("일봉 종가 형식 — {error}")),
            None if !found.pending.is_empty() => Err(format!(
                "일봉 색인을 아직 데우는 중 — {}",
                found.pending.join(", ")
            )),
            None if !found.unread.is_empty() => Err(found.unread.join("; ")),
            None => Ok(None),
        }
    }

    /// Starts one background warmer for `market` unless one is running.
    pub fn spawn_warm(self: &Arc<Self>, lake: PathBuf, market: &str) {
        let market = market_key(market);
        let flag = usize::from(market == "US");
        if self.warming[flag].swap(true, Ordering::AcqRel) {
            return;
        }
        let index = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name(format!("surface-d1-warm-{market}"))
            .spawn(move || {
                index.warm(&lake, market);
                index.warming[flag].store(false, Ordering::Release);
            });
        if spawned.is_err() {
            self.warming[flag].store(false, Ordering::Release);
        }
    }

    /// Warms both markets in the background (`serve` start).
    pub fn spawn_warm_all(self: &Arc<Self>, lake: PathBuf) {
        for market in MARKETS {
            self.spawn_warm(lake.clone(), market);
        }
    }

    /// The months a request for `symbol` uses, newest first, stopping once
    /// they hold `stop_at` daily bars of it (`usize::MAX` = every month: a
    /// daily-grain answer is one view over the lane's whole stored history,
    /// module notes "Paging"; the last-close reads stop at one bar).
    fn find(
        &self,
        lake: &Path,
        market: &'static str,
        symbol: &str,
        listing: &[(String, Option<u64>)],
        stop_at: usize,
    ) -> Found {
        self.find_sync(lake, market, symbol, listing, stop_at, SYNC_MONTHS)
    }

    /// [`D1Index::find`] decoding at most `sync` cold months itself (`0` = the months held only,
    /// every other one `pending` — a read that must not decode on the request,
    /// [`daily_tail_held`]).
    fn find_sync(
        &self,
        lake: &Path,
        market: &'static str,
        symbol: &str,
        listing: &[(String, Option<u64>)],
        stop_at: usize,
        sync: usize,
    ) -> Found {
        self.finds.fetch_add(1, Ordering::AcqRel);
        let mut found = Found {
            months: Vec::new(),
            pending: Vec::new(),
            unread: Vec::new(),
        };
        let mut bars = 0usize;
        let mut sync = sync;
        for (month, generation) in listing {
            let Some(generation) = *generation else {
                continue;
            };
            let key: Key = (market, month.clone());
            let held = match self.cached(&key, generation) {
                Some(held) => Some(held),
                None => {
                    if let Some(why) = self.recent_failure(&key, Some(generation)) {
                        found.unread.push(format!("{month}: {why}"));
                        continue;
                    }
                    if sync > 0 {
                        sync -= 1;
                        match self.load(lake, &key, generation) {
                            Some(Ok(month)) => Some(month),
                            Some(Err(why)) => {
                                found.unread.push(format!("{month}: {why}"));
                                continue;
                            }
                            None => None,
                        }
                    } else {
                        None
                    }
                }
            };
            match held {
                Some(held) => {
                    bars += held.of(symbol).len();
                    found
                        .unread
                        .extend(held.quarantined.iter().map(|q| format!("{month}: {q}")));
                    found.months.push((month.clone(), held));
                    if bars >= stop_at {
                        break;
                    }
                }
                None => found.pending.push(month.clone()),
            }
        }
        found
    }

    /// The newest `months` of `listing`, newest first, each held or decoded now ([`VERDICT_MONTHS`]):
    /// a month another reader is decoding is waited for (up to [`WAIT_LOADING`]), none is left to
    /// the background warmer and none starts it. `pending` = a month still not readable after that
    /// (decoded at another generation, or the wait ran out); `unread` = one that failed.
    fn find_window(
        &self,
        lake: &Path,
        market: &'static str,
        listing: &[(String, Option<u64>)],
        months: usize,
    ) -> Found {
        let mut found = Found {
            months: Vec::new(),
            pending: Vec::new(),
            unread: Vec::new(),
        };
        for (month, generation) in listing.iter().take(months) {
            let Some(generation) = *generation else {
                continue;
            };
            let key: Key = (market, month.clone());
            let deadline = Instant::now() + WAIT_LOADING;
            let held = loop {
                if let Some(held) = self.cached(&key, generation) {
                    break Some(held);
                }
                if let Some(why) = self.recent_failure(&key, Some(generation)) {
                    found.unread.push(format!("{month}: {why}"));
                    break None;
                }
                match self.load(lake, &key, generation) {
                    Some(Ok(held)) => break Some(held),
                    Some(Err(why)) => {
                        found.unread.push(format!("{month}: {why}"));
                        break None;
                    }
                    None => {
                        let busy = self
                            .loading
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .contains(&key);
                        if !busy {
                            // The other reader finished between its load and this look.
                            if let Some(held) = self.cached(&key, generation) {
                                break Some(held);
                            }
                            found.pending.push(month.clone());
                            break None;
                        }
                        if Instant::now() >= deadline {
                            found.pending.push(month.clone());
                            break None;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            };
            if let Some(held) = held {
                found
                    .unread
                    .extend(held.quarantined.iter().map(|q| format!("{month}: {q}")));
                found.months.push((month.clone(), held));
            }
        }
        found
    }
}

fn prefix(market: &str, tf: &str) -> String {
    format!("{BARS_DATASET}/market={market}/tf={tf}")
}

/// `(period=YYYY-MM, generation CURRENT names)` of the market's `D1`
/// directory, newest first.
fn scan(lake: &Path, market: &str) -> std::io::Result<Vec<(String, Option<u64>)>> {
    let dir = lake.join(prefix(market, "D1"));
    let mut months: Vec<String> = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            name.strip_prefix("period=").is_some_and(|m| {
                m.len() == 7
                    && m.bytes().enumerate().all(|(i, b)| {
                        if i == 4 {
                            b == b'-'
                        } else {
                            b.is_ascii_digit()
                        }
                    })
            })
        })
        .collect();
    months.sort_unstable_by(|a, b| b.cmp(a));
    Ok(months
        .into_iter()
        .map(|month| {
            let generation = layout::read_current(&dir.join(&month)).ok().flatten();
            (month, generation)
        })
        .collect())
}

/// The lake root of `reads`.
pub fn lake_root(root: &Path) -> PathBuf {
    root.join(LAKE_ROOT)
}

/// Every instrument with a daily bar in the lake's newest two `D1` months of `market`, after the
/// daily index holds every month whole ([`D1Index::warm`]) — the names the desk's prepared
/// answers are computed for (`super::super::prepared`, FIX-1025 E12): a read on a partly warmed
/// index answers on partial history, the batch never does.
pub(crate) fn d1_symbols(reads: &InstrumentReads, market: &str) -> Result<Vec<String>, String> {
    let lake = lake_root(reads.root());
    let market = market_key(market);
    reads.index().warm(&lake, market);
    let listing =
        scan(&lake, market).map_err(|error| format!("일봉 목록을 읽지 못함 — {error}"))?;
    let mut out = std::collections::BTreeSet::new();
    for (month, generation) in listing.iter().take(2) {
        let Some(generation) = *generation else {
            continue;
        };
        match reads.index().cached(&(market, month.clone()), generation) {
            Some(held) => out.extend(held.index.keys().map(|symbol| symbol.to_string())),
            None => {
                return Err(format!(
                    "{month} 일봉을 색인에 올리지 못함 — {}",
                    reads
                        .index()
                        .recent_failure(&(market, month.clone()), Some(generation))
                        .unwrap_or_else(|| "다른 읽기가 아직 올리는 중".to_owned())
                ));
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// The daily index of `market` warmed whole ([`D1Index::warm`]): every month the lake lists held at
/// its generation; `Err` = the first month not held and why, in words. An answer read before that
/// is on partial history — the kept instrument answers (`super::super::prepared`) keep none such.
pub(crate) fn d1_whole(reads: &InstrumentReads, market: &str) -> Result<(), String> {
    let lake = lake_root(reads.root());
    let market = market_key(market);
    reads.index().warm(&lake, market);
    let listing =
        scan(&lake, market).map_err(|error| format!("일봉 목록을 읽지 못함 — {error}"))?;
    for (month, generation) in &listing {
        let Some(generation) = *generation else {
            continue;
        };
        let key = (market, month.clone());
        if reads.index().cached(&key, generation).is_none() {
            return Err(format!(
                "{month} 일봉을 색인에 올리지 못함 — {}",
                reads
                    .index()
                    .recent_failure(&key, Some(generation))
                    .unwrap_or_else(|| "다른 읽기가 아직 올리는 중".to_owned())
            ));
        }
    }
    Ok(())
}

// ── intraday (M1 · M5) ──────────────────────────────────────────────────────

/// Committed intraday partitions the first page (no `before`) reads at most
/// (newest first); an older page is bounded by [`INTRADAY_COLD_PER_PAGE`].
const INTRADAY_PARTITIONS: usize = 20;
/// Trading days whose partitions are not in the cache (a whole-partition
/// verify and decode each — about a million KR rows) an older page reads at
/// most; the page then says `has_older` with a cursor at the oldest day it read.
const INTRADAY_COLD_PER_PAGE: usize = 6;
/// Instruments the intraday cache keeps rows of (the most recently asked).
const INTRADAY_SYMBOLS: usize = 64;
/// Partitions the intraday cache keeps (both markets, `M1` and `M5`, `bars`
/// and `bars_ext`): every stored day, so a desk paging back through the whole
/// history does not decode a partition twice (2026-10-10: 33 + 32 KR and
/// 25 + 24 US day partitions). A kept partition holds only the recently asked
/// instruments' rows.
const INTRADAY_CACHE_PARTS: usize = 192;
/// A generation holding more rows than this is refused before it is decoded.
const INTRADAY_MAX_PARTITION_ROWS: u64 = 5_000_000;

/// One cached intraday partition at one generation: each asked instrument's rows, read on their
/// own (an instrument held without rows has none in the partition), and the generation's files as
/// its manifest lists them — another instrument of the generation is read from its files without
/// reading `CURRENT` or the manifest again (a `bars` minute day's manifest is 1.1–1.6 MB of JSON,
/// 2026-10-30).
#[derive(Debug)]
struct Thin {
    generation: u64,
    files: Option<Arc<GenerationFiles>>,
    by_symbol: HashMap<Box<str>, Arc<Month>>,
    /// When an instrument was last added (eviction order).
    stamp: u64,
}

#[derive(Debug, Default)]
struct IntradayHeld {
    parts: HashMap<String, Thin>,
    /// The instruments asked for, the most recent last (at most [`INTRADAY_SYMBOLS`]).
    recent: std::collections::VecDeque<Box<str>>,
    clock: u64,
}

/// Intraday partitions, shared by requests, keyed by the dataset, the
/// partition path below it and the generation `CURRENT` names (a moved
/// generation is read again). A KR minute partition holds about half a million
/// rows of every instrument, so a partition is kept **thin**: the rows of the
/// instruments asked for lately ([`INTRADAY_SYMBOLS`]), each read on its own
/// when first asked — a second chart of an instrument, or its other timeframe,
/// is answered from memory, and memory stays a few MB instead of whole
/// partitions (2026-09-29: the whole-partition cache held about one KR day, so
/// every M5 answer decoded ten partitions again, ~3 s). An instrument not held
/// reads only its own rows of each partition (2026-10-27: it decoded every row
/// of every partition and thinned them, 9–16.5 s for a cold KR M5 first page —
/// `read_committed_bars_in_one`).
#[derive(Debug, Default)]
pub struct IntradayCache {
    held: Mutex<IntradayHeld>,
}

impl IntradayCache {
    fn get_or_load(
        &self,
        lake: &Path,
        dataset: &str,
        partition: &str,
        generation: u64,
        symbol: &str,
    ) -> Result<Option<Arc<Month>>, String> {
        let key = format!("{dataset}/{partition}");
        let mut known: Option<Arc<GenerationFiles>> = None;
        {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(at) = held.recent.iter().position(|s| &**s == symbol) {
                let asked = held.recent.remove(at);
                held.recent.extend(asked);
            } else {
                held.recent.push_back(symbol.into());
                while held.recent.len() > INTRADAY_SYMBOLS {
                    held.recent.pop_front();
                }
            }
            if let Some(thin) = held.parts.get(&key)
                && thin.generation == generation
            {
                if let Some(month) = thin.by_symbol.get(symbol) {
                    return Ok(Some(Arc::clone(month)));
                }
                known = thin.files.clone();
            }
        }
        // `generation` is what `CURRENT` named moments ago (the caller's listing): files read for
        // it before are its files.
        let Some((month, files)) = decode_partition(
            lake,
            dataset,
            partition,
            INTRADAY_MAX_PARTITION_ROWS,
            Some((symbol, known.as_deref())),
        )?
        else {
            return Ok(None);
        };
        let month = Arc::new(month);
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.clock += 1;
        let stamp = held.clock;
        let recent: HashSet<Box<str>> = held.recent.iter().cloned().collect();
        let thin = held.parts.entry(key).or_insert_with(|| Thin {
            generation: month.generation,
            files: None,
            by_symbol: HashMap::new(),
            stamp,
        });
        if thin.generation != month.generation {
            thin.generation = month.generation;
            thin.files = None;
            thin.by_symbol.clear();
        }
        if thin.files.is_none() {
            thin.files = files.map(Arc::new);
        }
        // Only the instruments still asked lately stay (memory bounded as before).
        thin.by_symbol.retain(|name, _| recent.contains(name));
        thin.by_symbol.insert(symbol.into(), Arc::clone(&month));
        thin.stamp = stamp;
        while held.parts.len() > INTRADAY_CACHE_PARTS {
            let Some(oldest) = held
                .parts
                .iter()
                .min_by_key(|(_, thin)| thin.stamp)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            held.parts.remove(&oldest);
        }
        Ok(Some(month))
    }

    /// Whether `partition` of `dataset` at `generation` is held with
    /// `symbol`'s rows (a read of it decodes nothing).
    fn holds(&self, dataset: &str, partition: &str, generation: u64, symbol: &str) -> bool {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.parts
            .get(&format!("{dataset}/{partition}"))
            .is_some_and(|thin| {
                thin.generation == generation && thin.by_symbol.contains_key(symbol)
            })
    }

    /// Rows held (diagnostics and tests).
    pub fn rows(&self) -> usize {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.parts
            .values()
            .flat_map(|thin| thin.by_symbol.values())
            .map(|month| month.row_count())
            .sum()
    }

    /// What the cache keeps (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3): partitions, those
    /// holding their generation's file list, instruments kept lately, rows and their bytes.
    pub fn census(&self) -> serde_json::Value {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut rows, mut row_bytes, mut lanes) = (0_usize, 0_usize, 0_usize);
        for month in held.parts.values().flat_map(|thin| thin.by_symbol.values()) {
            lanes += 1;
            rows += month.row_count();
            row_bytes += month.row_bytes();
        }
        serde_json::json!({
            "partitions": held.parts.len(),
            "with_file_lists": held.parts.values().filter(|thin| thin.files.is_some()).count(),
            "instruments": held.recent.len(),
            "lanes": lanes,
            "rows": rows,
            "row_bytes": row_bytes,
        })
    }

    /// Partitions held (diagnostics and tests).
    pub fn partitions(&self) -> usize {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .parts
            .len()
    }
}

/// A trading day's committed partitions: `(day directory, [(partition, generation)])`.
type DayPartitions = (String, Vec<(String, u64)>);

/// The committed partitions of `market` / `tf`, newest first: each
/// `date=YYYY-MM-DD` directory (`stock_domain::lake::bars_partition` places
/// an intraday bar by its trading day) — or `period=YYYY-MM` should a writer
/// grain by month — either holding `CURRENT` itself or split into
/// `bucket=NN` sub-partitions that do (`bars_partition_bucketed`; which
/// bucket holds an instrument depends on the writer's bucket count, so every
/// bucket of a day is read).
fn intraday_listing(
    lake: &Path,
    dataset: &str,
    market: &str,
    tf: Tf,
) -> std::io::Result<Vec<DayPartitions>> {
    intraday_listing_where(lake, dataset, market, tf, &|_| true)
}

/// [`intraday_listing`] of the day directories `keep` keeps (by name): the `CURRENT`s of the
/// others are not read.
fn intraday_listing_where(
    lake: &Path,
    dataset: &str,
    market: &str,
    tf: Tf,
    keep: &dyn Fn(&str) -> bool,
) -> std::io::Result<Vec<DayPartitions>> {
    let dir = lake.join(format!("{dataset}/market={market}/tf={}", tf.code()));
    let mut out = Vec::new();
    for day in intraday_days(&dir, keep)? {
        let parts = day_partitions(&dir, market, tf, &day);
        if !parts.is_empty() {
            out.push((day, parts));
        }
    }
    Ok(out)
}

/// The day directories (`date=…` / `period=…`) of a `tf` folder `keep` keeps, newest first.
fn intraday_days(dir: &Path, keep: &dyn Fn(&str) -> bool) -> std::io::Result<Vec<String>> {
    let mut days: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.starts_with("date=") || name.starts_with("period="))
        .filter(|name| keep(name))
        .collect();
    days.sort_unstable_by(|a, b| label_of(b).cmp(label_of(a)));
    Ok(days)
}

/// The committed partitions of one day directory of a `tf` folder `dir`: the day itself, or its
/// buckets (each with `CURRENT`).
fn day_partitions(dir: &Path, market: &str, tf: Tf, day: &str) -> Vec<(String, u64)> {
    let day_dir = dir.join(day);
    let rel = format!("market={market}/tf={}/{day}", tf.code());
    let mut parts = Vec::new();
    if let Ok(Some(generation)) = layout::read_current(&day_dir) {
        parts.push((rel, generation));
    } else if let Ok(entries) = std::fs::read_dir(&day_dir) {
        let mut buckets: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("bucket="))
            .collect();
        buckets.sort_unstable();
        for bucket in buckets {
            if let Ok(Some(generation)) = layout::read_current(&day_dir.join(&bucket)) {
                parts.push((format!("{rel}/{bucket}"), generation));
            }
        }
    }
    parts
}

fn label_of(name: &str) -> &str {
    name.split_once('=').map_or(name, |(_, label)| label)
}

/// Whether `market` has any committed `tf` partition (the timeframe list) — the newest day with
/// one ends the look.
fn intraday_available(lake: &Path, market: &str, tf: Tf) -> bool {
    let dir = lake.join(format!("{BARS_DATASET}/market={market}/tf={}", tf.code()));
    intraday_days(&dir, &|_| true).is_ok_and(|days| {
        days.iter()
            .any(|day| !day_partitions(&dir, market, tf, day).is_empty())
    })
}

fn intraday_blank(market: &str, tf: Tf) -> String {
    format!(
        "분봉 적재 전 — lake 에 이 시장({market}) {} 파티션 없음",
        tf.code()
    )
}

/// `timeframes[]` of an answer. `live` = the collector's live cache holds
/// minutes of the instrument (intraday is then available without the lake).
fn timeframes(lake: &Path, market: &str, live: bool) -> Value {
    let intraday = |tf: Tf| {
        // M5 is served from M1 when no M5 partition exists (`read_intraday`).
        let available = live
            || intraday_available(lake, market, tf)
            || (tf == Tf::M5 && intraday_available(lake, market, Tf::M1));
        json!({
            "tf": tf.code(),
            "available": available,
            "blank_reason": if available { Value::Null } else { json!(intraday_blank(market, tf)) },
        })
    };
    json!([
        {"tf": "D1", "available": true, "blank_reason": null},
        intraday(Tf::M5),
        intraday(Tf::M1),
        // Rolled up from the same completed daily bars (`ROLLUP_RULE`).
        {"tf": "W1", "available": true, "blank_reason": null},
        {"tf": "MN1", "available": true, "blank_reason": null},
    ])
}

// ── overlays (`chart-overlays` rule) ─────────────────────────────────────────

/// The overlay rule version (bump on any change of a formula or window).
pub const OVERLAY_RULE: &str = "chart-overlays.2026-10-18.completed.6";
/// Moving-average windows (bars).
const MA_WINDOWS: [usize; 4] = [5, 20, 60, 120];
/// Bollinger window and width (population standard deviations).
const BOLLINGER_WINDOW: usize = 20;
const BOLLINGER_STD: f64 = 2.0;
/// Volume-profile window (latest bars), minimum bars and display bins.
const PROFILE_LOOKBACK: usize = 120;
const PROFILE_MIN_BARS: usize = 60;
const PROFILE_BINS: usize = 24;
/// The 252-session range window (daily only; legacy wire name `range_52w`).
const RANGE_WINDOW: usize = 252;
/// Period-return windows (sessions back from the last completed close): one
/// week, one, three and six months, one year — `period_returns` (desk key-stat
/// strip, 2026-10-14 G5). Year to date is the change from the last close of the
/// previous calendar year, read from the served bars' trade dates.
const RETURN_WINDOWS: [(&str, usize); 5] =
    [("w1", 5), ("m1", 21), ("m3", 63), ("m6", 126), ("y1", 252)];

/// A receipt for chart geometry, not a company-analysis or runner input pin.
/// Filter before calculating, then align each point back to the displayed
/// candles. Incomplete candles anywhere in the input (not only the tail) are
/// excluded, and their displayed overlay points are null.
///
/// `week_keys` (daily charts: one ISO-week key per series row) feeds the
/// structure overlay's completed-week gaps; they are filtered with the rows.
/// `edge` (daily charts: the session dates and the market summaries) feeds the
/// MEA-16 `edge_stats` overlay; its dates are filtered with the rows too.
/// (The unit tests' form: no price basis, every bar on it.)
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn completed_overlays(
    series: &[Row],
    complete: &[bool],
    from: usize,
    labels: &[String],
    tf: Tf,
    completion_source: &str,
    week_keys: Option<&[i64]>,
    edge: Option<&EdgeInput>,
) -> Value {
    completed_overlays_on(
        series,
        complete,
        from,
        labels,
        tf,
        completion_source,
        week_keys,
        edge,
        None,
        0,
        0,
        None,
    )
}

/// The geometry receipt above, with the daily bars' price basis (`basis`, aligned
/// with `series`), which the `edge_stats` overlay reads the instrument's own
/// statistics on ([`edge::edge_overlay_on`]), and the first bar on the served
/// view's basis (`basis_from`, module doc "Price basis" — the bars after the
/// view's last cut): the bars before it enter no drawn overlay (their points
/// are null and `input_basis.excluded` names them `BEFORE_PRICE_BASIS_CUT`),
/// the way the analysis producer reads only the bars after the last cut
/// (`stock_analysis::compute`). The instrument's own `edge_stats` still read
/// the whole view, cut into its segments. `set_from` (≤ `from`) is the first
/// bar the single-set overlays read (module notes, "Paging": the per-row
/// values read every bar, the zones, swings, structure, patterns, volume
/// profile, 52-week range and `edge_stats` the window a chart request always
/// gave them); the view `basis` is read from there too. `avwap_anchor` is the bar the person
/// clicked for an anchored VWAP (`avwap_anchor=`, the bar's start in Unix seconds — [`vwap`]).
#[allow(clippy::too_many_arguments)]
fn completed_overlays_on(
    series: &[Row],
    complete: &[bool],
    from: usize,
    labels: &[String],
    tf: Tf,
    completion_source: &str,
    week_keys: Option<&[i64]>,
    edge: Option<&EdgeInput>,
    basis: Option<&EdgeBasis>,
    basis_from: usize,
    set_from: usize,
    avwap_anchor: Option<i64>,
) -> Value {
    assert_eq!(series.len(), complete.len());
    assert_eq!(series.len() - from, labels.len());
    assert!(set_from <= from);
    // The edge basis is the whole view's from the single-set window on
    // (completion only); every drawn value reads the completed bars on the
    // served basis.
    let kept_basis: Option<EdgeBasis> =
        basis.map(|basis| basis.window_from(set_from).kept(&complete[set_from..]));
    let finished = complete;
    let usable: Vec<bool> = complete
        .iter()
        .enumerate()
        .map(|(i, done)| *done && i >= basis_from)
        .collect();
    let complete = usable.as_slice();
    let kept: Vec<Row> = series
        .iter()
        .zip(complete)
        .filter_map(|(row, done)| done.then_some(*row))
        .collect();
    let kept_weeks: Option<Vec<i64>> = week_keys.filter(|k| k.len() == series.len()).map(|keys| {
        keys.iter()
            .zip(complete)
            .filter_map(|(key, done)| done.then_some(*key))
            .collect()
    });
    let kept_edge: Option<EdgeInput> =
        edge.filter(|e| e.days.len() == series.len())
            .map(|e| EdgeInput {
                days: e
                    .days
                    .iter()
                    .zip(complete)
                    .filter_map(|(day, done)| done.then_some(*day))
                    .collect(),
                kernel_volume: e
                    .kernel_volume
                    .as_ref()
                    .filter(|volumes| volumes.len() == series.len())
                    .map(|volumes| {
                        volumes
                            .iter()
                            .zip(complete)
                            .filter_map(|(volume, done)| done.then_some(*volume))
                            .collect()
                    }),
                ..e.clone()
            });
    let kept_from = complete[..from].iter().filter(|done| **done).count();
    let kept_set_from = complete[..set_from].iter().filter(|done| **done).count();
    let kept_labels: Vec<String> = labels
        .iter()
        .zip(&complete[from..])
        .filter_map(|(label, done)| done.then_some(label.clone()))
        .collect();
    // The first bar on the served basis: the bars before it enter no drawn value, so a drawn
    // value's blank reason names the bars it reads by it.
    let cut_from = basis_from.min(series.len());
    let scope = if cut_from > 0 {
        "가격 기준 단절 뒤 완료 봉"
    } else {
        "완료 봉"
    };
    let mut value = overlays(
        &kept,
        kept_from,
        &kept_labels,
        tf,
        kept_weeks.as_deref(),
        kept_edge.as_ref(),
        kept_basis.as_ref(),
        kept_set_from,
        scope,
        avwap_anchor,
    );
    let align = |values: &mut Value| {
        if let Some(points) = values.as_array() {
            assert_eq!(points.len(), kept_labels.len());
            let mut next = points.iter();
            let aligned: Vec<Value> = complete[from..]
                .iter()
                .map(|done| {
                    if *done {
                        next.next().expect("completed point alignment").clone()
                    } else {
                        Value::Null
                    }
                })
                .collect();
            *values = json!(aligned);
        }
    };
    if let Some(ma) = value.get_mut("ma").and_then(Value::as_array_mut) {
        for item in ma {
            align(&mut item["values"]);
        }
    }
    if let Some(ema) = value.get_mut("ema").and_then(Value::as_array_mut) {
        for item in ema {
            align(&mut item["values"]);
        }
    }
    if let Some(band) = value.get_mut("bollinger") {
        for name in ["lower", "mid", "upper"] {
            align(&mut band[name]);
        }
    }
    if let Some(rsi) = value.get_mut("rsi") {
        align(&mut rsi["values"]);
    }
    if let Some(macd) = value.get_mut("macd") {
        for name in ["macd", "signal_line", "histogram"] {
            align(&mut macd[name]);
        }
    }
    if let Some(change) = value.get_mut("change_pct") {
        align(change);
    }
    if let Some(items) = value.get_mut("avwap").and_then(Value::as_array_mut) {
        for item in items {
            if item["series"].is_array() {
                align(&mut item["series"]);
            }
        }
    }
    // Hash the exact numerical geometry inputs and completion decisions in
    // fixed-width encoding; no large JSON copy and no invented lake generation.
    let fingerprint = |rows: &[Row], flags: &[bool]| {
        let mut hash = Sha256::new();
        hash.update(b"chart_geometry_input.v1\0");
        hash.update(tf.code().as_bytes());
        for (r, done) in rows.iter().zip(flags) {
            for n in [
                r.ts_ns,
                r.open,
                r.high,
                r.low,
                r.close,
                r.volume,
                r.turnover_raw,
                r.available_ns,
            ] {
                hash.update(n.to_le_bytes());
            }
            hash.update(r.revision.to_le_bytes());
            hash.update([r.scale, u8::from(*done)]);
        }
        hex::encode(hash.finalize())
    };
    let excluded: Vec<Value> = series
        .iter()
        .zip(complete)
        .enumerate()
        .filter(|(index, _)| !finished[*index])
        .map(|(index, (row, _))| {
            let mut bar = json!({
                "input_index": index,
                "start_ns": row.ts_ns.to_string(),
                "label": label_at(labels, from, index),
                "reason": "INCOMPLETE_BAR_OR_PERIOD",
            });
            blank::reason_nulls(&mut bar, |key: &str| match key {
                "label" => label_reason(labels, from, index),
                _ => unstated("chart input_basis.excluded", key),
            });
            bar
        })
        .collect();
    // The bars before the served basis's last cut, as one range (not a row per
    // bar): `null` when every bar is on the served basis.
    let before_cut = (cut_from > 0).then(|| {
        let mut range = json!({
            "reason": "BEFORE_PRICE_BASIS_CUT",
            "count": cut_from,
            "first_on_basis_index": cut_from,
            "first_on_basis_label": label_at(labels, from, cut_from),
        });
        blank::reason_nulls(&mut range, |key: &str| match key {
            "first_on_basis_label" if cut_from >= series.len() => blank::not_applicable(
                "단절 뒤 봉 없음 — 이 쪽까지 읽은 봉이 모두 가격 기준 단절 앞",
            ),
            "first_on_basis_label" => label_reason(labels, from, cut_from),
            _ => unstated("chart input_basis.before_price_basis_cut", key),
        });
        range
    });
    // Why no bar of `bars` entered the drawn values: each is still forming or lies
    // before the served basis's last cut.
    let nothing_kept = |bars: std::ops::Range<usize>| -> Value {
        if bars.is_empty() {
            return blank::not_applicable("이 쪽에 표시된 봉 없음");
        }
        let forming = bars.clone().any(|i| !finished[i]);
        match (forming, bars.start < cut_from) {
            (true, true) => blank::not_applicable(
                "봉이 모두 진행 중(미완료)이거나 가격 기준 단절 앞 — 계산에 넣은 봉 없음",
            ),
            (true, false) => blank::not_ready(
                "봉이 모두 진행 중(미완료) — 완료되면 계산에 넣음",
                None,
                None,
                "",
            ),
            (false, _) => blank::not_applicable(
                "봉이 모두 가격 기준 단절 앞 — 겹침은 단절 뒤 봉부터(price_basis.overlay_from)",
            ),
        }
    };
    value["input_basis"] = json!({
        "schema_version": "chart_overlay_basis.v1",
        "role": "INDEPENDENT_CHART_GEOMETRY",
        "analysis_link": "NOT_LINKED",
        "completion_source": completion_source,
        "input_sha256": fingerprint(series, complete),
        "completed_sha256": fingerprint(&kept, &vec![true; kept.len()]),
        "input_count": series.len(),
        "completed_count": kept.len(),
        "visible_completed_count": kept_labels.len(),
        "completed_through": kept_labels.last(),
        "completed_start_ns": kept.last().map(|r| r.ts_ns.to_string()),
        "excluded": excluded,
        "before_price_basis_cut": before_cut,
        "single_set_from_index": set_from,
        "status": if kept.is_empty() { "NOT_READY" } else { "READY" },
    });
    blank::reason_nulls(&mut value["input_basis"], |key: &str| match key {
        "completed_through" => nothing_kept(from..series.len()),
        "completed_start_ns" => nothing_kept(0..series.len()),
        "before_price_basis_cut" => blank::not_applicable(
            "가격 기준 단절 앞이라 뺀 봉 없음 — 겹침은 읽은 봉 전체로 계산(price_basis.overlay_from 없음)",
        ),
        _ => unstated("chart input_basis", key),
    });
    value
}

/// A statistic rounded two digits past the price scale (a drawn value, not
/// a price — prices stay decimal strings).
fn stat(value: f64, scale: u8) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    let factor = 10f64.powi(i32::from(scale) + 2);
    json!((value * factor).round() / factor)
}

fn pct(value: f64) -> Value {
    if value.is_finite() {
        json!((value * 100.0).round() / 100.0)
    } else {
        Value::Null
    }
}

/// Overlays over `series` (every bar assembled, oldest first); the served
/// bars are `series[from..]`, and every array is aligned with them. Each
/// point uses only bars up to and including its own (no look-ahead). The
/// per-row values read every bar of `series`; the single-set overlays (zones,
/// swings, structure, patterns, volume profile, 52-week range, `edge_stats`)
/// read `series[set_from..]` (`edge` and `week_keys` are aligned with
/// `series`, `basis` with `series[set_from..]`). `scope` names the bars
/// `series` holds — what a blank value's reason counts. `avwap_anchor` = the clicked bar's start
/// (Unix seconds) for the `PICKED` anchored VWAP ([`vwap`]); the anchored VWAPs read every bar of
/// `series` (an anchor may lie before the single-set window), their anchors found as [`vwap`]
/// states.
#[allow(clippy::too_many_arguments)]
fn overlays(
    series: &[Row],
    from: usize,
    labels: &[String],
    tf: Tf,
    week_keys: Option<&[i64]>,
    edge: Option<&EdgeInput>,
    basis: Option<&EdgeBasis>,
    set_from: usize,
    scope: &str,
    avwap_anchor: Option<i64>,
) -> Value {
    let rule = json!({
        "ma": "단순 이동평균(종가, 창 5·20·60·120봉) — stock_data::indicators::sma, 창이 차기 전은 null",
        "ema": ema::EMA_RULE_TEXT,
        "rsi": oscillators::RSI_RULE_TEXT,
        "macd": oscillators::MACD_RULE_TEXT,
        "bollinger": "20봉 단순 이동평균 ± 2 모표준편차(종가) — stock_data::indicators::bollinger_bands",
        "volume_profile": format!("최근 120봉(최소 60) 가격 범위를 24칸으로 나누고 봉마다 거래량을 저가–고가에 균등 분배(stockbot overhead_supply 와 같은 분배). {}", vwap::VALUE_AREA_RULE_TEXT),
        "vwap": vwap::VWAP_RULE_TEXT,
        "avwap": vwap::AVWAP_RULE_TEXT,
        "cvd": cvd::CVD_RULE_TEXT,
        "swings": "확정 스윙 고저(ATR 정규 지그재그, 기본 매개변수) — stock_data::structure::detect_swings · 지지 = 마지막 종가 아래 가장 높은 스윙 저점, 저항 = 위 가장 낮은 스윙 고점",
        "zones": ZONES_RULE_TEXT,
        "structure": STRUCTURE_RULE_TEXT,
        "patterns": patterns::PATTERNS_RULE_TEXT,
        "setups": setups::SETUPS_RULE_TEXT,
        "edge_stats": edge::EDGE_RULE_TEXT,
        "range_52w": "최근 완료 일봉 252세션 고가 최고·저가 최저와 마지막 종가의 위치(%) — 달력 52주 범위는 별도 미구현",
        "change_pct": "직전 봉 종가 대비 종가 변화율(%)",
        "period_returns": "마지막 완료 종가의 기간 변화율(%) — 5·21·63·126·252세션 전 종가 대비, 연초 이후 = 지난해 마지막 완료 종가 대비(일봉만)",
    });
    let Some(first) = series.first() else {
        return json!({"rule_version": OVERLAY_RULE, "rules": rule, "blank_reason": "봉 없음"});
    };
    // A lane the lake holds at two scales (a US name that traded under $1, lead a2 10-20 IRWD) is
    // read at its largest scale, as the lake's own analysis reads it (`stock-analysis`
    // `compute::rescale`), so the overlays and the setups judge the bars the lake judged.
    let scale = series.iter().map(|r| r.scale).max().unwrap_or(first.scale);
    let lifted: Vec<Row>;
    let series: &[Row] = if series.iter().any(|r| r.scale != scale) {
        let Some(rows) = at_scale(series, scale) else {
            return json!({
                "rule_version": OVERLAY_RULE, "rules": rule,
                "blank_reason": "봉 가격을 가장 큰 자릿수로 맞추다 범위를 넘음 — 겹쳐 그릴 값을 내지 않음",
            });
        };
        lifted = rows;
        &lifted
    } else {
        series
    };
    let price = |raw: i64| Price::new(raw, scale).ok();
    let closes: Vec<Price> = series.iter().filter_map(|r| price(r.close)).collect();
    if closes.len() != series.len() {
        return json!({"rule_version": OVERLAY_RULE, "rules": rule, "blank_reason": "가격 자릿수가 범위 밖"});
    }
    let to = series.len();
    let at = |f: &dyn Fn(&[Price]) -> Option<f64>| -> Vec<Value> {
        (from..to)
            .map(|i| f(&closes[..=i]).map_or(Value::Null, |v| stat(v, scale)))
            .collect()
    };
    let last_close = to_f64(closes[to - 1]);
    let ma: Vec<Value> = MA_WINDOWS
        .iter()
        .map(|&w| {
            let values = at(&|c: &[Price]| sma(c, w).ok().flatten());
            let last = sma(&closes, w).ok().flatten();
            let mut item = json!({
                "window": w,
                "values": values,
                "last": last.map_or(Value::Null, |v| stat(v, scale)),
                "close_vs_pct": last.map_or(Value::Null, |v| pct((last_close / v - 1.0) * 100.0)),
            });
            blank::reason_nulls(&mut item, |key: &str| match key {
                "last" => average_blank("이동평균", w, to, scope),
                "close_vs_pct" if last.is_none() => average_blank("이동평균", w, to, scope),
                "close_vs_pct" => blank::unjudgeable(
                    "마지막 종가 대비 % 가 유한하지 않음",
                    "종가·이동평균",
                    "유한하지 않음",
                ),
                _ => unstated("chart overlays.ma", key),
            });
            item
        })
        .collect();
    let band = |pick: fn((f64, f64, f64)) -> f64| {
        at(&move |c: &[Price]| {
            bollinger_bands(c, BOLLINGER_WINDOW, BOLLINGER_STD)
                .ok()
                .flatten()
                .map(pick)
        })
    };
    let bollinger = json!({
        "window": BOLLINGER_WINDOW,
        "num_std": BOLLINGER_STD,
        "lower": band(|b| b.0),
        "mid": band(|b| b.1),
        "upper": band(|b| b.2),
    });
    let change: Vec<Value> = (from..to)
        .map(|i| {
            if i == 0 {
                return Value::Null;
            }
            let prev = to_f64(closes[i - 1]);
            if prev > 0.0 {
                pct((to_f64(closes[i]) / prev - 1.0) * 100.0)
            } else {
                Value::Null
            }
        })
        .collect();
    // The anchored VWAPs read every bar (an anchor may lie before the single-set window); their
    // daily anchors are found in that window.
    let avwap = vwap::anchored_overlay(&vwap::Anchoring {
        whole: series,
        set_from: set_from.min(from),
        from,
        labels,
        tf,
        picked_s: avwap_anchor,
    });
    // The single-set overlays' window (doc above).
    let set_from = set_from.min(from);
    let (whole, from) = (series, from);
    let series = &whole[set_from..];
    let from = from - set_from;
    let week_keys = week_keys.and_then(|keys| keys.get(set_from..));
    let edge_window: Option<EdgeInput> = edge.map(|input| EdgeInput {
        days: input
            .days
            .get(set_from..)
            .map(<[i32]>::to_vec)
            .unwrap_or_default(),
        kernel_volume: input
            .kernel_volume
            .as_ref()
            .and_then(|volumes| volumes.get(set_from..))
            .map(<[Option<i64>]>::to_vec),
        ..input.clone()
    });
    let edge = edge_window.as_ref();
    // The setups' segments (`setups::LaneCuts`): the view's cuts by session, else the bars as
    // stored (lead 46 C1-1, the lake's and the runner's window).
    let setup_cuts = basis.and_then(setups::edge_cuts);
    let setup_cuts = match &setup_cuts {
        Some(cuts) => setups::LaneCuts::View(cuts),
        None => setups::LaneCuts::Stored {
            kr: edge.is_some_and(|e| e.market == "KR"),
        },
    };
    let (zones_overlay, zone_set) = zones(series, from, labels, scale, tf);
    // Without the daily inputs the setups are blank from the bars alone (nothing is judged).
    let judge_setups = setups::SetupsSource::Judge;
    let edge_blank = |why: String| {
        json!({
            "rule_version": stock_data::edge::stats::EDGE_STATS_RULE,
            "role": "OBSERVE_ONLY",
            "blank_reason": why,
        })
    };
    let edge_stats = match (tf, edge) {
        (Tf::D1, Some(input)) => match kernel_bars(series, scale) {
            Ok(bars) => edge::edge_overlay_on(&bars, from, zone_set.as_ref(), input, basis),
            Err(why) => edge_blank(format!("봉을 커널 입력으로 옮길 수 없음 — {why}")),
        },
        (Tf::D1, None) => {
            edge_blank("거래일을 해석할 수 없는 봉이 있어 사건 날짜를 정할 수 없음".into())
        }
        _ => edge_blank("조건부 빈도는 일봉 차트에서만(사건·결과 = 완료 일봉)".into()),
    };
    let row_from = from + set_from;
    json!({
        "rule_version": OVERLAY_RULE,
        "rules": rule,
        "ma": ma,
        "ema": ema::ema_overlay(&closes, row_from, scale, scope),
        "rsi": oscillators::rsi_overlay(&closes, row_from, scope),
        "macd": oscillators::macd_overlay(&closes, row_from, scale, scope),
        "bollinger": bollinger,
        "change_pct": change,
        "volume_profile": volume_profile(series, labels, from, scale, tf),
        "vwap": vwap::session_blank(tf),
        "avwap": avwap,
        "swings": swings(series, from, labels, scale),
        "zones": zones_overlay,
        "structure": structure(series, from, labels, scale, zone_set.as_ref(), week_keys),
        "patterns": match kernel_bars(series, scale) {
            Ok(bars) => patterns::patterns_overlay(tf, &bars, from, scale, &|i| label_at(labels, from, i)),
            Err(why) => json!({
                "rule_version": patterns::PATTERN_RULE, "role": "OBSERVE_ONLY", "items": null,
                "blank_reason": format!("봉을 커널 입력으로 옮길 수 없음 — {why}"),
            }),
        },
        "setups": setups::chart_setups(tf, setups::kernel_input(series, scale, edge.and_then(|e| e.kernel_volume.as_deref())), edge.map(|e| e.days.as_slice()), edge.and_then(|e| stock_analysis::scan_setups::setup_money_floor(e.market)), edge.and_then(|e| e.f4.as_ref()), &setup_cuts, from, scale, &|i| label_at(labels, from, i), edge.map_or(&judge_setups, |e| &e.setups)),
        "edge_stats": edge_stats,
        "period_returns": if tf == Tf::D1 { period_returns(series, from, labels) } else {
            json!({"blank_reason": "기간 변화율은 일봉에서(완료 종가)"})
        },
        "range_52w": if tf == Tf::D1 { range_52w(series, from, labels, scale) } else {
            json!({"blank_reason": match tf {
                Tf::W1 | Tf::MN1 => "주봉·월봉 — 252세션 범위는 일봉에서",
                _ => "분봉 — 252세션 범위는 일봉에서",
            }})
        },
        "blank_reason": null,
    })
}

/// Label of `series[i]`, where `labels` names the served bars `series[from..]`.
fn label_at(labels: &[String], from: usize, i: usize) -> Value {
    i.checked_sub(from)
        .and_then(|k| labels.get(k))
        .map_or(Value::Null, |l| json!(l))
}

/// Why [`label_at`] names no bar `i`: only the served bars `series[from..]` carry a label, so a
/// bar before the page's first one — read for the overlays (warm-up, the single-set window) but
/// not served — has none.
fn label_reason(labels: &[String], from: usize, i: usize) -> Value {
    match labels.first() {
        Some(first) if i < from => blank::not_applicable(format!(
            "이 쪽 첫 표시 봉({first})보다 앞선 봉 — 날짜는 이 쪽에 표시된 봉에만 붙음"
        )),
        None if i < from => blank::not_applicable(
            "이 쪽에 표시된 완료 봉 없음 — 계산에만 읽은 앞선 봉이라 날짜를 붙이지 않음",
        ),
        _ => blank::unjudgeable(
            format!("봉 번호 {i} 가 이 쪽 표시 봉 목록 밖 — 날짜 라벨 없음"),
            "chart labels",
            "범위 밖",
        ),
    }
}

/// A cell of `source` a chart builder left blank with no cause stated for it — a field added
/// without its reason; names the field so the gap reads as what it is.
fn unstated(source: &str, key: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음 — 이 칸의 빈 사유가 정의되지 않음(개발 누락)"),
        source,
        "값 없음",
    )
}

/// Why a moving average's `last` is blank (`stock_data::indicators::sma`, `ema_series`): fewer
/// than `window` of the `have` bars it reads (`scope` names them), or an average that is not a
/// positive finite number (the kernels' `None` once the window is full).
fn average_blank(name: &str, window: usize, have: usize, scope: &str) -> Value {
    if have < window {
        blank::not_ready(
            format!("{scope} {have}개 — {name} {window}봉 창이 아직 차지 않음"),
            u64::try_from(have).ok(),
            u64::try_from(window).ok(),
            "봉",
        )
    } else {
        blank::unjudgeable(
            format!("{name} {window}봉 값이 0 이하이거나 유한하지 않음 — 표시하지 않음"),
            "종가",
            "0 이하·유한하지 않음",
        )
    }
}

/// The drawn volume-by-price distribution (24 display bins) and, on a daily answer, the value
/// area of the analysis producer's histogram ([`vwap::value_area_cell`] — POC · VAH · VAL, the
/// overview's `vp_*` function; its bins are not the display bins).
fn volume_profile(series: &[Row], labels: &[String], from: usize, scale: u8, tf: Tf) -> Value {
    let start = series.len().saturating_sub(PROFILE_LOOKBACK);
    let window = &series[start..];
    if window.len() < PROFILE_MIN_BARS {
        return json!({
            "bins": null,
            "blank_reason": format!("봉 {}개 — 매물대 분포는 최소 {PROFILE_MIN_BARS}봉", window.len()),
        });
    }
    let unit = 10f64.powi(i32::from(scale));
    let lo = window.iter().map(|r| r.low).min().unwrap_or(0) as f64 / unit;
    let hi = window.iter().map(|r| r.high).max().unwrap_or(0) as f64 / unit;
    if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
        return json!({"bins": null, "blank_reason": "창 안 가격 범위가 없음(모든 봉 같은 가격)"});
    }
    let width = (hi - lo) / PROFILE_BINS as f64;
    let index = |p: f64| (((p - lo) / width) as usize).min(PROFILE_BINS - 1);
    let mut vols = [0f64; PROFILE_BINS];
    for r in window {
        let (h, l, c) = (
            r.high as f64 / unit,
            r.low as f64 / unit,
            r.close as f64 / unit,
        );
        let v = r.volume.max(0) as f64;
        if h <= l {
            vols[index(c)] += v;
            continue;
        }
        for (i, slot) in vols
            .iter_mut()
            .enumerate()
            .take(index(h) + 1)
            .skip(index(l))
        {
            let bin_lo = lo + i as f64 * width;
            let overlap = h.min(bin_lo + width) - l.max(bin_lo);
            if overlap > 0.0 {
                *slot += v * overlap / (h - l);
            }
        }
    }
    let total: f64 = vols.iter().sum();
    if total.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return json!({"bins": null, "blank_reason": "창 안 거래량 합이 0"});
    }
    let poc = vols.iter().enumerate().fold(
        0usize,
        |best, (i, v)| if *v > vols[best] { i } else { best },
    );
    let bins: Vec<Value> = vols
        .iter()
        .enumerate()
        .map(|(i, v)| {
            json!({
                "lo": stat(lo + i as f64 * width, scale),
                "hi": stat(lo + (i + 1) as f64 * width, scale),
                "volume": v.round(),
                "share": (v / total * 10_000.0).round() / 10_000.0,
            })
        })
        .collect();
    let (area, area_why) = match vwap::value_area_cell(series, scale, tf) {
        Ok(area) => (area, Value::Null),
        Err(why) => (Value::Null, why),
    };
    let mut profile = json!({
        "bars_used": window.len(),
        "from": label_at(labels, from, start),
        "to": labels.last(),
        "poc_index": poc,
        "bins": bins,
        "value_area": area,
        "value_area_blank_reason": area_why,
        "blank_reason": null,
    });
    blank::reason_nulls(&mut profile, |key: &str| match key {
        "from" => label_reason(labels, from, start),
        "to" => blank::not_applicable("이 쪽에 표시된 완료 봉 없음 — 매물대 창 끝 날짜 없음"),
        _ => unstated("chart overlays.volume_profile", key),
    });
    profile
}

/// `series` with every price (and turnover) re-expressed at `scale` (no row above it; exact,
/// `None` on overflow).
fn at_scale(series: &[Row], scale: u8) -> Option<Vec<Row>> {
    series
        .iter()
        .map(|r| {
            let factor = 10i64.checked_pow(u32::from(scale.checked_sub(r.scale)?))?;
            let lift = |raw: i64| raw.checked_mul(factor);
            Some(Row {
                open: lift(r.open)?,
                high: lift(r.high)?,
                low: lift(r.low)?,
                close: lift(r.close)?,
                turnover_raw: if r.turnover_raw == NO_TURNOVER {
                    NO_TURNOVER
                } else {
                    lift(r.turnover_raw)?
                },
                scale,
                ..*r
            })
        })
        .collect()
}

fn kernel_bars(series: &[Row], scale: u8) -> Result<Vec<Bar>, String> {
    series
        .iter()
        .map(|r| {
            let p = |raw: i64| Price::new(raw, scale).map_err(|e| e.to_string());
            Bar::new(
                r.ts_ns,
                p(r.open)?,
                p(r.high)?,
                p(r.low)?,
                p(r.close)?,
                r.volume,
            )
            .map_err(|e| e.to_string())
        })
        .collect()
}

fn swings(series: &[Row], from: usize, labels: &[String], scale: u8) -> Value {
    let bars = match kernel_bars(series, scale) {
        Ok(bars) => bars,
        Err(why) => {
            return json!({"pivots": null, "blank_reason": format!("봉을 커널 입력으로 옮길 수 없음 — {why}")});
        }
    };
    let volumes: Vec<i64> = series.iter().map(|r| r.volume).collect();
    let found = match detect_swings(&bars, &SwingParams::default(), Some(&volumes)) {
        Ok(found) => found,
        Err(why) => {
            return json!({"pivots": null, "blank_reason": format!("스윙 계산 불가 — {why}")});
        }
    };
    let last = bars.last().map(Bar::close);
    let (support, resistance) = match last.map(|close| nearest_swing_levels(&bars, close)) {
        Some(Ok(levels)) => levels,
        _ => (None, None),
    };
    let pivots: Vec<Value> = found
        .iter()
        .filter(|s| s.idx >= from)
        .map(|s| {
            json!({
                "date": label_at(labels, from, s.idx),
                "kind": if s.kind == SwingKind::High { "HIGH" } else { "LOW" },
                "price": decimal(s.price.raw(), i64::from(scale)),
            })
        })
        .collect();
    let level =
        |p: Option<Price>| p.map_or(Value::Null, |p| json!(decimal(p.raw(), i64::from(scale))));
    json!({
        "pivots": pivots,
        "support": level(support),
        "resistance": level(resistance),
        "support_blank_reason": if support.is_none() { json!("마지막 종가 아래 확정 스윙 저점 없음") } else { Value::Null },
        "resistance_blank_reason": if resistance.is_none() { json!("마지막 종가 위 확정 스윙 고점 없음") } else { Value::Null },
        "blank_reason": null,
    })
}

/// What the chart's zones are to the runner (`zones.runner`, the
/// desk-vs-runner audit, 2026-10-04 §A): the desk's observation. The runner
/// reads one nearest support zone of its own — weekly swings and the
/// detection levels included (`composition/derive.rs` through
/// `nearest_support_zone`, `STRUCTURE.ZONES`) — which it publishes
/// (`runtime.sqlite` generation 17) and the chart draws first from
/// `ui.runtime_instrument.v1` `structure_zone`, as it does the runner's
/// scenario and position levels (the desk's `levelsOf`).
pub const ZONES_RUNNER: &str = "러너 미사용 관측 — 러너가 판정에 쓰는 존은 '러너 지지 존' 상자(STRUCTURE.ZONES, 기준 시각과 함께) · 러너 시나리오·포지션 레벨 선과 함께 먼저 그림";

/// The `zones` overlay rule in words (the desk shows it as the source note).
pub const ZONES_RULE_TEXT: &str = "지지·저항 존(stock_data::structure::zones) — 확정 스윙 저점·고점(스윙 겹침과 같은 규칙)마다 \
    상자 하나: 저점 존 = [저점, 저점+폭], 고점 존 = [고점−폭, 고점], 폭 = 그 봉의 꼬리를 확정 봉 ATR 0.25~0.5배로 묶음(존끼리 겹치지 않게 자름). \
    피벗은 확정 봉부터 존재(확정 지연), 0.25 ATR 안의 새 피벗은 기존 존에 합류(상자는 그대로). 상태 = 종가 기준: 반대편 마감 = 이탈(BROKEN), \
    이탈 뒤 떨어졌다가 다시 닿고 이탈 쪽에 마감 = 역할 전환(FLIPPED), 원래 쪽 마감 = 회복(ACTIVE). 강도 = 근거 갈래 수 + 접촉 횟수(최대 5) — \
    표시용 가중이지 매매 점수가 아님. 일봉은 마지막 봉 기준 전일 고저·이동평균·추세선 레벨을 0.25 ATR 안이면 근거로 붙임. 위·아래 각 3개, 가까운 순";

/// One zone's wire form. `label(i)` names bar `i` (or `null`).
pub(crate) fn zone_value(
    zone: &Zone,
    rank: usize,
    as_of: Option<usize>,
    label: &dyn Fn(usize) -> Value,
) -> Value {
    zone_value_with(zone, rank, as_of, label, &beyond_series)
}

/// Why a caller's `label` names no bar `i` when it labels every bar the zones were built on
/// (`ui.scenario_request.v1`, `ui.symbol_plan.v1`): `i` lies past that series.
fn beyond_series(i: usize) -> Value {
    blank::unjudgeable(
        format!("존이 가리키는 봉(번호 {i})이 날짜를 붙인 일봉 목록 밖"),
        "zone bar index",
        "범위 밖",
    )
}

/// [`zone_value`] with `unlabelled(i)` = why `label` names no bar `i` (the chart labels only its
/// served bars, [`label_reason`]). A blank cell says why: the zone's state (`role` while
/// `BROKEN`, `broken_at` never broken, `last_reaction` no finished touch run, `age_bars` no last
/// bar) or its bar's missing label.
fn zone_value_with(
    zone: &Zone,
    rank: usize,
    as_of: Option<usize>,
    label: &dyn Fn(usize) -> Value,
    unlabelled: &dyn Fn(usize) -> Value,
) -> Value {
    let px = |p: Price| decimal(p.raw(), i64::from(p.scale()));
    let kind = |k: SwingKind| if k == SwingKind::Low { "LOW" } else { "HIGH" };
    let last_reaction = zone.last_reaction.map(|r| {
        let mut reaction = json!({"at": label(r.idx), "direction": r.direction.code()});
        blank::reason_nulls(&mut reaction, |key: &str| match key {
            "at" => unlabelled(r.idx),
            _ => unstated("zone last_reaction", key),
        });
        reaction
    });
    let pivots: Vec<Value> = zone
        .pivots
        .iter()
        .map(|p| {
            let mut pivot = json!({
                "at": label(p.idx),
                "kind": kind(p.kind),
                "price": px(p.price),
                "confirmed_at": label(p.confirmed_idx),
            });
            blank::reason_nulls(&mut pivot, |key: &str| match key {
                "at" => unlabelled(p.idx),
                "confirmed_at" => unlabelled(p.confirmed_idx),
                _ => unstated("zone pivots", key),
            });
            pivot
        })
        .collect();
    let mut value = json!({
        "id": format!("z{}", zone.ordinal),
        "rank": rank,
        "origin": if zone.origin == SwingKind::Low { "SWING_LOW" } else { "SWING_HIGH" },
        "role": zone.role().map(|role| match role {
            ZoneRole::Support => "SUPPORT",
            ZoneRole::Resistance => "RESISTANCE",
            ZoneRole::Auto => "AUTO",
        }),
        "state": zone.state.code(),
        "lo": px(zone.lo),
        "hi": px(zone.hi),
        "created_at": label(zone.created_idx),
        "confirmed_at": label(zone.confirmed_idx),
        "confirm_lag_bars": zone.confirmed_idx - zone.created_idx,
        "age_bars": as_of.map(|i| i.saturating_sub(zone.created_idx)),
        "state_since": label(zone.state_since_idx),
        "broken_at": zone.broken_idx.map_or(Value::Null, label),
        "flips": zone.flips,
        "touches": zone.touches,
        "last_reaction": last_reaction,
        "sources": zone.sources.iter().map(|s| s.name()).collect::<Vec<_>>(),
        "families": zone.families,
        "strength": zone.strength,
        "pivots": pivots,
    });
    blank::reason_nulls(&mut value, |key: &str| match key {
        "role" => blank::not_applicable("이탈(BROKEN)한 존 — 지금 맡은 지지·저항 역할 없음"),
        "created_at" => unlabelled(zone.created_idx),
        "confirmed_at" => unlabelled(zone.confirmed_idx),
        "state_since" => unlabelled(zone.state_since_idx),
        "broken_at" => zone.broken_idx.map_or_else(
            || blank::not_applicable("종가로 이탈한 적 없는 존 — 이탈 시각 없음"),
            unlabelled,
        ),
        "age_bars" => blank::not_applicable("기준 봉 없음(빈 봉 목록) — 존 나이 계산 불가"),
        // The pivot bar starts the first touch run; a run still going is no reaction yet.
        "last_reaction" => blank::not_ready(
            "존을 만든 봉부터 마지막 봉까지 접촉이 끊긴 적 없음 — 끝난 반응 없음",
            None,
            None,
            "",
        ),
        _ => unstated("zone", key),
    });
    value
}

/// A [`ZoneSet`]'s wire form — shared by the chart overlay and the
/// `ui.scenario_request.v1` / outlook `levels.zones` block.
///
/// Supports and resistances are the nearest `per_side` of each (support order
/// = `hi` descending, the order "the next support below" reads); `broken` are
/// the most recent `per_side` breaks at or after bar `visible_from` (a break
/// before the drawn window has nothing to draw). `counts` are the totals
/// before the cut.
pub fn zones_value(set: &ZoneSet, visible_from: usize, label: &dyn Fn(usize) -> Value) -> Value {
    zones_value_with(set, visible_from, label, &beyond_series)
}

/// [`zones_value`] with `unlabelled(i)` = why `label` names no bar `i` ([`zone_value_with`]).
/// The set's own blanks say why: `as_of` / `as_of_close` an empty series, `atr` the ATR's warm-up
/// (`atr_period` + 1 bars, `stock_data::indicators::wilder_atr_prefixes`) or a zero range.
fn zones_value_with(
    set: &ZoneSet,
    visible_from: usize,
    label: &dyn Fn(usize) -> Value,
    unlabelled: &dyn Fn(usize) -> Value,
) -> Value {
    let n = set.params.per_side;
    let as_of = set.as_of_idx;
    let supports = set.supports();
    let resistances = set.resistances();
    let broken: Vec<&Zone> = set
        .broken()
        .into_iter()
        .filter(|z| z.broken_idx.is_some_and(|i| i >= visible_from))
        .collect();
    let list = |zones: &[&Zone]| -> Vec<Value> {
        zones
            .iter()
            .take(n)
            .enumerate()
            .map(|(i, z)| zone_value_with(z, i + 1, as_of, label, unlabelled))
            .collect()
    };
    let empty = if set.zones.is_empty() {
        json!("확정 스윙이 없어 존 없음")
    } else {
        Value::Null
    };
    let mut value = json!({
        "rule_version": ZONE_RULE,
        "role": "OBSERVE_ONLY",
        "runner": ZONES_RUNNER,
        "per_side": n,
        "as_of": as_of.map_or(Value::Null, label),
        "as_of_close": set.as_of_close.map(|p| decimal(p.raw(), i64::from(p.scale()))),
        "atr": set.atr.map(|a| a.stat()),
        "supports": list(&supports),
        "resistances": list(&resistances),
        "broken": list(&broken),
        "counts": {
            "zones": set.zones.len(),
            "supports": supports.len(),
            "resistances": resistances.len(),
            "broken": broken.len(),
        },
        "blank_reason": empty,
    });
    let period = set.params.swing.atr_period;
    blank::reason_nulls(&mut value, |key: &str| match key {
        "as_of" => as_of.map_or_else(
            || blank::not_applicable("봉 없음 — 존의 기준 봉 없음"),
            unlabelled,
        ),
        "as_of_close" => blank::not_applicable("봉 없음 — 기준 종가 없음"),
        "atr" => {
            let bars = as_of.map_or(0, |i| i + 1);
            if bars <= period {
                blank::not_ready(
                    format!("봉 {bars}개 — ATR({period}) 값은 봉 {}개부터", period + 1),
                    u64::try_from(bars).ok(),
                    u64::try_from(period + 1).ok(),
                    "봉",
                )
            } else {
                blank::unjudgeable(
                    "ATR 이 0 — 봉의 고저 폭(true range)이 모두 0",
                    "봉 고가·저가",
                    "폭 0",
                )
            }
        }
        _ => unstated("zones", key),
    });
    value
}

/// The `zones` overlay over the completed series (every assembled bar, so a
/// zone born before the served window keeps its history). Daily charts attach
/// the as-of key levels the scenario uses minus the weekly and detector ones
/// (this reader has no exchange calendar to roll completed weeks, and no
/// detection); other timeframes carry the swing evidence only. The zone set
/// itself is returned beside its wire form for the structure overlay's
/// zone evidence.
fn zones(
    series: &[Row],
    from: usize,
    labels: &[String],
    scale: u8,
    tf: Tf,
) -> (Value, Option<ZoneSet>) {
    let bars = match kernel_bars(series, scale) {
        Ok(bars) => bars,
        Err(why) => {
            return (
                json!({"rule_version": ZONE_RULE, "blank_reason": format!("봉을 커널 입력으로 옮길 수 없음 — {why}")}),
                None,
            );
        }
    };
    let key = if tf == Tf::D1 {
        bars.last().and_then(|last| {
            let atr = wilder_atr(&bars, 14).ok().flatten();
            build_key_levels(
                &KeyLevelInputs {
                    d1: &bars,
                    w1: &[],
                    price: last.close(),
                    atr,
                    detections: &[],
                },
                None,
            )
            .ok()
        })
    } else {
        None
    };
    match build_zones(&bars, key.as_ref(), None) {
        Ok(set) => {
            let mut value = zones_value_with(&set, from, &|i| label_at(labels, from, i), &|i| {
                label_reason(labels, from, i)
            });
            value["level_sources"] = json!(if key.is_some() {
                "D1_ASOF_PRIOR_MA_TRENDLINE"
            } else {
                "SWINGS_ONLY"
            });
            (value, Some(set))
        }
        Err(why) => (
            json!({"rule_version": ZONE_RULE, "blank_reason": format!("존 계산 불가 — {why}")}),
            None,
        ),
    }
}

/// The `structure` overlay rule in words (the desk shows it as the source note).
pub const STRUCTURE_RULE_TEXT: &str = "시장구조 증거(stock_data::structure::market_structure, LuxAlgo 공개 정의를 참고한 독립 구현, \
    CC BY-NC-SA 4.0 개인 사용) — 관측 전용, 매매 판단·순위·손절 입력 아님. 피벗 두 깊이: 스윙 = 존과 같은 확정 지그재그, \
    내부 = 좌우 5봉 프랙털(5봉 뒤 확정). 확정된 피벗을 그 뒤 봉 종가가 넘으면 돌파 — 추세와 같은 쪽 BOS, 반대쪽 CHoCH(첫 돌파는 BOS). \
    오더블록 = 돌파를 만든 움직임의 시작점(피벗~돌파 사이 최저 저가/최고 고가)에서 거슬러 올라간 마지막 반대색 봉의 고저, 돌파 봉에 확정, \
    다시 닿으면 재방문, 먼 쪽 끝을 종가로 관통하면 무효. FVG = 세 봉 갭(1봉 고가 < 3봉 저가 또는 반대, 폭 ≥ 0.1 ATR), 3봉에 확정, \
    다시 들어오면 접촉·끝까지 꼬리로 메우면 채움·먼 쪽 끝 종가 관통이면 무효. 일봉 차트는 완료된 주봉(다음 주 첫 봉이 나온 뒤)으로도 FVG — \
    진행 중인 주봉은 쓰지 않음. 동일 고점·저점 = 좌우 3봉 프랙털 연속 두 피벗이 0.1 ATR 안이고 사이에 더 높은(낮은) 봉이 없을 때. \
    유동성 스윕 = 살아 있는 스윙 고점(저점)을 꼬리로 넘고 종가는 되돌아온 봉. 추세선 돌파 = 직전 봉까지로 맞춘 추세선(지지·저항 존과 같은 추세선 규칙)의 \
    그 봉 위치를 종가가 넘음 — 지난 선을 다시 그리지 않음. 존 근거 = 위 증거가 존 상자 ±0.25 ATR 안이면 별도 목록으로(존 순위·강도는 그대로)";
/// Order blocks / gaps listed per direction (per frame for gaps), latest first.
const STRUCTURE_BOXES_PER_SIDE: usize = 3;
/// Equal highs/lows listed, latest first.
const STRUCTURE_EQUAL_LEVELS: usize = 10;

/// The `structure` overlay (DAT-25, observe-only) over the completed series:
/// events on the served bars, the latest live order blocks and gaps, the
/// latest equal highs/lows, and which structure items sit at which zone.
/// `week_keys` (daily charts) adds gaps of completed ISO weeks.
fn structure(
    series: &[Row],
    from: usize,
    labels: &[String],
    scale: u8,
    zone_set: Option<&ZoneSet>,
    week_keys: Option<&[i64]>,
) -> Value {
    let blank = |why: String| json!({"rule_version": STRUCTURE_RULE, "role": "OBSERVE_ONLY", "blank_reason": why});
    let bars = match kernel_bars(series, scale) {
        Ok(bars) => bars,
        Err(why) => return blank(format!("봉을 커널 입력으로 옮길 수 없음 — {why}")),
    };
    let ms = match build_market_structure(&bars, week_keys, from, None) {
        Ok(ms) => ms,
        Err(why) => return blank(format!("시장구조 계산 불가 — {why}")),
    };
    let label = |i: usize| label_at(labels, from, i);
    // Why `label(i)` is null: the bar lies before the page's first served bar.
    let unlabelled = |i: usize| label_reason(labels, from, i);
    let px = |p: Price| decimal(p.raw(), i64::from(scale));
    let breaks: Vec<Value> = ms
        .breaks
        .iter()
        .filter(|b| b.idx >= from)
        .map(|b| {
            let mut item = json!({
                "type": b.kind.code(),
                "depth": b.depth.code(),
                "direction": b.direction.code(),
                "level": px(b.level),
                "pivot_at": label(b.pivot_idx),
                "pivot_confirmed_at": label(b.pivot_confirmed_idx),
                "at": label(b.idx),
            });
            blank::reason_nulls(&mut item, |key: &str| match key {
                "pivot_at" => unlabelled(b.pivot_idx),
                "pivot_confirmed_at" => unlabelled(b.pivot_confirmed_idx),
                "at" => unlabelled(b.idx),
                _ => unstated("chart structure.breaks", key),
            });
            item
        })
        .collect();
    let sweeps: Vec<Value> = ms
        .sweeps
        .iter()
        .filter(|s| s.idx >= from)
        .map(|s| {
            let mut item = json!({
                "direction": s.direction.code(),
                "level": px(s.level),
                "pivot_at": label(s.pivot_idx),
                "pivot_confirmed_at": label(s.pivot_confirmed_idx),
                "at": label(s.idx),
                "extreme": px(s.extreme),
                "levels_swept": s.levels_swept,
            });
            blank::reason_nulls(&mut item, |key: &str| match key {
                "pivot_at" => unlabelled(s.pivot_idx),
                "pivot_confirmed_at" => unlabelled(s.pivot_confirmed_idx),
                "at" => unlabelled(s.idx),
                _ => unstated("chart structure.sweeps", key),
            });
            item
        })
        .collect();
    let trendline_breaks: Vec<Value> = ms
        .trendline_breaks
        .iter()
        .map(|t| {
            let mut item = json!({
                "direction": t.direction.code(),
                "level": px(t.level),
                "at": label(t.idx),
                "slope": stat(t.slope, scale),
                "touches": t.touches,
            });
            blank::reason_nulls(&mut item, |key: &str| match key {
                "at" => unlabelled(t.idx),
                "slope" => blank::unjudgeable(
                    "추세선 기울기가 유한하지 않음",
                    "stock_data::structure::market_structure",
                    "유한하지 않음",
                ),
                _ => unstated("chart structure.trendline_breaks", key),
            });
            item
        })
        .collect();
    let mut equal: Vec<_> = ms
        .equal_levels
        .iter()
        .filter(|e| e.confirmed_idx >= from || e.taken_idx.is_none())
        .collect();
    equal.sort_by_key(|e| std::cmp::Reverse(e.confirmed_idx));
    let equal_levels: Vec<Value> = equal
        .iter()
        .take(STRUCTURE_EQUAL_LEVELS)
        .map(|e| {
            let mut item = json!({
                "type": if e.kind == SwingKind::High { "EQH" } else { "EQL" },
                "lo": px(e.lo),
                "hi": px(e.hi),
                "first_at": label(e.first_idx),
                "second_at": label(e.second_idx),
                "confirmed_at": label(e.confirmed_idx),
                "taken_at": e.taken_idx.map_or(Value::Null, label),
            });
            let untaken = if e.kind == SwingKind::High {
                "아직 뚫리지 않음 — 이후 고가가 이 동일 고점 위로 나간 봉 없음"
            } else {
                "아직 뚫리지 않음 — 이후 저가가 이 동일 저점 아래로 나간 봉 없음"
            };
            blank::reason_nulls(&mut item, |key: &str| match key {
                "first_at" => unlabelled(e.first_idx),
                "second_at" => unlabelled(e.second_idx),
                "confirmed_at" => unlabelled(e.confirmed_idx),
                "taken_at" => e
                    .taken_idx
                    .map_or_else(|| blank::not_applicable(untaken), &unlabelled),
                _ => unstated("chart structure.equal_levels", key),
            });
            item
        })
        .collect();
    let latest = |mut idx: Vec<usize>, confirmed: &dyn Fn(usize) -> usize| {
        idx.sort_by(|a, b| confirmed(*b).cmp(&confirmed(*a)).then(b.cmp(a)));
        idx.truncate(STRUCTURE_BOXES_PER_SIDE);
        idx
    };
    let mut blocks: Vec<usize> = Vec::new();
    for direction in [Bias::Bull, Bias::Bear] {
        let live: Vec<usize> = (0..ms.order_blocks.len())
            .filter(|&i| {
                let b = &ms.order_blocks[i];
                b.direction == direction && b.state() != BlockState::Invalidated
            })
            .collect();
        blocks.extend(latest(live, &|i| ms.order_blocks[i].confirmed_idx));
    }
    blocks.sort_unstable();
    let order_blocks: Vec<Value> = blocks
        .iter()
        .map(|&i| {
            let b = &ms.order_blocks[i];
            let mut item = json!({
                "id": format!("ob{i}"),
                "direction": b.direction.code(),
                "depth": b.depth.code(),
                "cause": b.cause.code(),
                "state": b.state().code(),
                "lo": px(b.lo),
                "hi": px(b.hi),
                "created_at": label(b.idx),
                "confirmed_at": label(b.confirmed_idx),
                "age_bars": ms.as_of_idx.map(|k| k.saturating_sub(b.idx)),
                "mitigated_at": b.mitigated_idx.map_or(Value::Null, label),
            });
            blank::reason_nulls(&mut item, |key: &str| match key {
                "created_at" => unlabelled(b.idx),
                "confirmed_at" => unlabelled(b.confirmed_idx),
                "age_bars" => blank::not_applicable("봉 없음 — 나이를 셀 기준 봉 없음"),
                "mitigated_at" => b.mitigated_idx.map_or_else(
                    || {
                        blank::not_applicable(
                            "재방문 없음(ACTIVE) — 돌파 뒤 오더블록에 다시 닿은 봉 없음",
                        )
                    },
                    &unlabelled,
                ),
                _ => unstated("chart structure.order_blocks", key),
            });
            item
        })
        .collect();
    let mut gaps: Vec<usize> = Vec::new();
    for frame in [GapFrame::Chart, GapFrame::Higher] {
        for direction in [Bias::Bull, Bias::Bear] {
            let live: Vec<usize> = (0..ms.fair_value_gaps.len())
                .filter(|&i| {
                    let g = &ms.fair_value_gaps[i];
                    g.frame == frame && g.direction == direction && g.state().is_live()
                })
                .collect();
            gaps.extend(latest(live, &|i| ms.fair_value_gaps[i].confirmed_idx));
        }
    }
    gaps.sort_unstable();
    let fair_value_gaps: Vec<Value> = gaps
        .iter()
        .map(|&i| {
            let g = &ms.fair_value_gaps[i];
            let mut item = json!({
                "id": format!("fvg{i}"),
                "direction": g.direction.code(),
                "frame": if g.frame == GapFrame::Higher { "W1" } else { "CHART" },
                "state": g.state().code(),
                "lo": px(g.lo),
                "hi": px(g.hi),
                "created_at": label(g.created_idx),
                "confirmed_at": label(g.confirmed_idx),
                "age_bars": ms.as_of_idx.map(|k| k.saturating_sub(g.created_idx)),
                "touched_at": g.touched_idx.map_or(Value::Null, label),
            });
            blank::reason_nulls(&mut item, |key: &str| match key {
                "created_at" => unlabelled(g.created_idx),
                "confirmed_at" => unlabelled(g.confirmed_idx),
                "age_bars" => blank::not_applicable("봉 없음 — 나이를 셀 기준 봉 없음"),
                "touched_at" => g.touched_idx.map_or_else(
                    || {
                        blank::not_applicable(
                            "다시 들어온 적 없음(OPEN) — 확정 뒤 갭 안으로 들어온 봉 없음",
                        )
                    },
                    &unlabelled,
                ),
                _ => unstated("chart structure.fair_value_gaps", key),
            });
            item
        })
        .collect();
    let (zone_evidence, evidence_blank) =
        match zone_set.map(|set| structure_zone_evidence(set, &ms)) {
            Some(Ok(list)) => (
                list.iter()
                    .map(|e| {
                        json!({
                            "zone_id": format!("z{}", e.ordinal),
                            "sources": e.sources.iter().map(|s| s.name()).collect::<Vec<_>>(),
                        })
                    })
                    .collect::<Vec<_>>(),
                Value::Null,
            ),
            Some(Err(why)) => (Vec::new(), json!(format!("존 근거 대조 불가 — {why}"))),
            None => (Vec::new(), json!("존 목록 없음")),
        };
    let mut value = json!({
        "rule_version": STRUCTURE_RULE,
        "role": "OBSERVE_ONLY",
        "as_of": ms.as_of_idx.map_or(Value::Null, label),
        "params": {
            "internal_len": ms.params.internal_len,
            "equal_len": ms.params.equal_len,
            "equal_atr": ms.params.equal_atr,
            "fvg_min_atr": ms.params.fvg_min_atr,
        },
        "higher_tf": if ms.higher_tf { json!("W1") } else { Value::Null },
        "higher_tf_blank_reason": if ms.higher_tf { Value::Null } else { json!("완료 주봉 FVG 는 일봉 차트에서만") },
        "breaks": breaks,
        "sweeps": sweeps,
        "trendline_breaks": trendline_breaks,
        "equal_levels": equal_levels,
        "order_blocks": order_blocks,
        "fair_value_gaps": fair_value_gaps,
        "zone_evidence": zone_evidence,
        "zone_evidence_blank_reason": evidence_blank,
        "counts": {
            "breaks": ms.breaks.len(),
            "sweeps": ms.sweeps.len(),
            "trendline_breaks": ms.trendline_breaks.len(),
            "equal_levels": ms.equal_levels.len(),
            "order_blocks": ms.order_blocks.len(),
            "order_blocks_live": ms.order_blocks.iter().filter(|b| b.state() != BlockState::Invalidated).count(),
            "fair_value_gaps": ms.fair_value_gaps.len(),
            "fair_value_gaps_live": ms.fair_value_gaps.iter().filter(|g| g.state().is_live()).count(),
        },
        "blank_reason": null,
    });
    blank::reason_nulls(&mut value, |key: &str| match key {
        "as_of" => ms.as_of_idx.map_or_else(
            || blank::not_applicable("봉 없음 — 시장구조의 기준 봉 없음"),
            &unlabelled,
        ),
        _ => unstated("chart structure", key),
    });
    value
}

/// Period returns over completed daily closes (G5): `w1`·`m1`·`m3`·`m6`·`y1`
/// = the last close against the close that many sessions back, `ytd` = against
/// the last close of the previous calendar year (found among the served bars'
/// trade dates — `series[from..]` carry labels). A window the series does not
/// reach, or a zero base, is `null` with its reason; nothing is filled in.
fn period_returns(series: &[Row], from: usize, labels: &[String]) -> Value {
    let Some(last) = series.last() else {
        return json!({"blank_reason": "봉 없음"});
    };
    let n = series.len();
    let change = |base: i64| -> Value {
        if base > 0 {
            pct((last.close - base) as f64 / base as f64 * 100.0)
        } else {
            Value::Null
        }
    };
    let mut out = serde_json::Map::new();
    for (key, back) in RETURN_WINDOWS {
        let value = if n > back {
            change(series[n - 1 - back].close)
        } else {
            Value::Null
        };
        out.insert(key.to_string(), value);
    }
    let last_label = labels.last().map(String::as_str);
    let year = last_label.and_then(|l| l.get(..4));
    // The last served bar of an earlier year: its index in `labels` is its offset from `from`.
    let ytd_base = year.and_then(|y| {
        labels
            .iter()
            .rposition(|l| l.get(..4).is_some_and(|ly| ly < y))
            .map(|k| (k, from + k))
    });
    out.insert(
        "ytd".to_string(),
        ytd_base.map_or(Value::Null, |(_, i)| change(series[i].close)),
    );
    out.insert(
        "ytd_base_date".to_string(),
        ytd_base.map_or(Value::Null, |(k, _)| json!(labels[k].as_str())),
    );
    out.insert(
        "as_of".to_string(),
        last_label.map_or(Value::Null, |l| json!(l)),
    );
    out.insert("blank_reason".to_string(), Value::Null);
    let mut value = Value::Object(out);
    blank::reason_nulls(&mut value, |key: &str| match key {
        "ytd" | "ytd_base_date" if ytd_base.is_none() => blank::unjudgeable(
            "받은 일봉 안에 지난해 마지막 거래일이 없음 — 연초 이후 변화율의 기준 종가 없음",
            "완료 일봉 거래일",
            "지난해 봉 없음",
        ),
        "as_of" => blank::not_applicable("받은 봉에 거래일 이름표가 없음"),
        k if RETURN_WINDOWS.iter().any(|(w, back)| *w == k && n <= *back) => {
            let back = RETURN_WINDOWS
                .iter()
                .find(|(w, _)| *w == k)
                .map_or(0, |(_, b)| *b);
            blank::unjudgeable(
                format!("완료 일봉 {n}세션 — {back}세션 전 종가가 없음"),
                "완료 일봉",
                "세션 부족",
            )
        }
        _ => blank::unjudgeable(
            "기준 종가가 0 이하 — 변화율 계산 불가",
            "완료 일봉 종가",
            "기준 0",
        ),
    });
    value
}

/// The bar of the 252-session high in `series` (the last [`RANGE_WINDOW`] bars — at least that
/// many; at a tie the latest): `range_52w`'s `high_date` and the `HIGH_52W` anchored VWAP's anchor.
fn high_52w_index(series: &[Row]) -> usize {
    let start = series.len().saturating_sub(RANGE_WINDOW);
    series[start..]
        .iter()
        .enumerate()
        .fold((0, i64::MIN), |best, (i, r)| {
            if r.high >= best.1 { (i, r.high) } else { best }
        })
        .0
        + start
}

fn range_52w(series: &[Row], from: usize, labels: &[String], scale: u8) -> Value {
    if series.len() < RANGE_WINDOW {
        return json!({
            "blank_reason": format!("완료 일봉 {}세션 — 252세션 범위는 {RANGE_WINDOW}세션 필요", series.len()),
        });
    }
    let start = series.len() - RANGE_WINDOW;
    let window = &series[start..];
    let hi_i = high_52w_index(series) - start;
    let hi = window[hi_i].high;
    let (lo_i, lo) = window
        .iter()
        .enumerate()
        .fold((0, i64::MAX), |best, (i, r)| {
            if r.low <= best.1 { (i, r.low) } else { best }
        });
    let close = window.last().map_or(0, |r| r.close);
    let position = if hi > lo {
        pct((close - lo) as f64 / (hi - lo) as f64 * 100.0)
    } else {
        Value::Null
    };
    let date = |i: usize| label_at(labels, from, start + i);
    let mut range = json!({
        "sessions": RANGE_WINDOW,
        "high": decimal(hi, i64::from(scale)),
        "high_date": date(hi_i),
        "low": decimal(lo, i64::from(scale)),
        "low_date": date(lo_i),
        "close": decimal(close, i64::from(scale)),
        "position_pct": position,
        "blank_reason": null,
    });
    blank::reason_nulls(&mut range, |key: &str| match key {
        "high_date" => label_reason(labels, from, start + hi_i),
        "low_date" => label_reason(labels, from, start + lo_i),
        "position_pct" if hi <= lo => blank::unjudgeable(
            "252세션 고가 최고와 저가 최저가 같음 — 범위 안 위치(%) 계산 불가",
            "완료 일봉 고가·저가",
            "범위 0",
        ),
        "position_pct" => blank::unjudgeable(
            "범위 안 위치(%)가 유한하지 않음",
            "완료 일봉 고가·저가·종가",
            "유한하지 않음",
        ),
        _ => unstated("chart overlays.range_52w", key),
    });
    range
}

// ── answers ─────────────────────────────────────────────────────────────────

/// `ui.instrument_chart.v1` of the daily bars without overlays (the P-01
/// drawer's mini chart).
pub fn read(reads: &InstrumentReads, inst: &Instrument, limit: usize) -> Answer {
    read_daily(reads, inst, Tf::D1, limit, false, None, None)
}

/// `ui.instrument_chart.v1` for a request's `tf`, overlays included (the
/// chart route). `ext` = intraday also takes the extended sessions, from the
/// lake's `bars_ext` and the live cache (module notes, "The live cache"); the
/// daily bars ignore it.
pub fn read_tf(
    reads: &InstrumentReads,
    inst: &Instrument,
    tf: Tf,
    limit: usize,
    ext: bool,
) -> Answer {
    read_tf_page(reads, inst, tf, limit, ext, None)
}

/// [`read_tf`] of the page that ends before `before` (Unix seconds,
/// exclusive — a served row's `row_ts`, as `older_cursor` gives it): the
/// `limit` bars that start before it (module notes, "Paging" — intraday
/// bars, or daily / weekly / monthly bars of the one daily view).
pub fn read_tf_page(
    reads: &InstrumentReads,
    inst: &Instrument,
    tf: Tf,
    limit: usize,
    ext: bool,
    before: Option<i64>,
) -> Answer {
    read_tf_page_anchored(reads, inst, tf, limit, ext, before, None, None)
}

/// [`read_tf_page`] with the bar the person clicked for an anchored VWAP (`avwap_anchor`, the
/// bar's start in Unix seconds — [`parse_avwap_anchor`], [`vwap`]) and the collector's lake the
/// CVD pane measures intraday bars from (`flow` — [`cvd`]; `None` = approximate bars only, said
/// so).
#[allow(clippy::too_many_arguments)]
pub fn read_tf_page_anchored(
    reads: &InstrumentReads,
    inst: &Instrument,
    tf: Tf,
    limit: usize,
    ext: bool,
    before: Option<i64>,
    avwap_anchor: Option<i64>,
    flow: Option<&FlowLake>,
) -> Answer {
    match tf {
        Tf::D1 | Tf::W1 | Tf::MN1 => read_daily(reads, inst, tf, limit, true, before, avwap_anchor),
        Tf::M1 | Tf::M5 => read_intraday(reads, inst, tf, limit, ext, before, avwap_anchor, flow),
    }
}

/// `avwap_anchor` of a request: the start of a served bar (`row_ts`, a positive whole number of
/// Unix seconds), or absent (`422` otherwise).
pub fn parse_avwap_anchor(anchor: Option<&str>) -> Result<Option<i64>, Refused> {
    match anchor {
        None => Ok(None),
        Some(text) => text
            .parse::<i64>()
            .ok()
            .filter(|s| *s > 0 && *s < i64::MAX / 1_000_000_000)
            .map(Some)
            .ok_or_else(|| {
                Refused::Invalid(
                    "INVALID_AVWAP_ANCHOR",
                    format!(
                        "avwap_anchor {text} — 앵커 봉의 시작 시각(row_ts, 유닉스 초, 양의 정수)"
                    ),
                )
            }),
    }
}

/// `before` of a request: a positive whole number of Unix seconds, or absent
/// (`422` otherwise).
pub fn parse_before(before: Option<&str>) -> Result<Option<i64>, Refused> {
    match before {
        None => Ok(None),
        Some(text) => text
            .parse::<i64>()
            .ok()
            .filter(|s| *s > 0 && *s < i64::MAX / 1_000_000_000)
            .map(Some)
            .ok_or_else(|| {
                Refused::Invalid(
                    "INVALID_BEFORE",
                    format!("before {text} — 봉 시작 시각(유닉스 초, 양의 정수)"),
                )
            }),
    }
}

/// `ext` of a request: `1` (extended sessions included) or `0`/absent.
pub fn check_ext(ext: Option<&str>) -> Result<bool, Refused> {
    match ext {
        None | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(other) => Err(Refused::Invalid(
            "INVALID_EXT",
            format!("ext {other} — 0(정규장만) 또는 1(장외 포함)"),
        )),
    }
}

/// Where a served intraday bar came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// A committed lake partition (`bars/…/tf=M1`).
    Lake,
    /// The collector's committed REST minute tape of the regular session (`bars_rest`, ⑩).
    LakeRest,
    /// The collector's live cache (`live_view.v2`).
    Live,
}

impl Source {
    const fn code(self) -> &'static str {
        match self {
            Source::Lake => "LAKE",
            Source::LakeRest => "LAKE_REST",
            Source::Live => "LIVE",
        }
    }
}

/// What an intraday bar's volume counts, as the desk labels it: the basis
/// `stock_data::volume_basis` states for the bar's source — the one table of
/// `(market, source_id)` → basis (`docs/research/2026-10-05-volume-basis.md`:
/// every KIS US intraday source is the exchanges' prints only, every KR one
/// KRX's prints only, NXT apart) — a five-minute bar over minutes of
/// different bases, or no stated basis. A source that table does not name
/// (the US day market) is stated as unstated, never assumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RowBasis {
    /// [`VolumeBasis::ExchangePrintsOnly`].
    ExchangePrintsOnly,
    /// [`VolumeBasis::Consolidated`].
    Consolidated,
    /// [`VolumeBasis::KrxOnly`].
    KrxOnly,
    /// [`VolumeBasis::KrxAndNxt`].
    KrxAndNxt,
    /// [`VolumeBasis::NxtOnly`].
    NxtOnly,
    /// A five-minute bar whose minutes carry different bases.
    Mixed,
    /// A source `stock_data::volume_basis` states no basis for.
    Unstated,
}

impl RowBasis {
    const ALL: [RowBasis; 7] = [
        RowBasis::ExchangePrintsOnly,
        RowBasis::Consolidated,
        RowBasis::KrxOnly,
        RowBasis::KrxAndNxt,
        RowBasis::NxtOnly,
        RowBasis::Mixed,
        RowBasis::Unstated,
    ];

    /// The stated basis of `source_id` rows of `market`.
    fn of(market: MarketId, source_id: Option<&str>) -> RowBasis {
        RowBasis::stated(source_id.and_then(|id| volume_basis(market, id)))
    }

    /// A stated basis, or [`RowBasis::Unstated`].
    fn stated(basis: Option<VolumeBasis>) -> RowBasis {
        match basis {
            Some(VolumeBasis::ExchangePrintsOnly) => RowBasis::ExchangePrintsOnly,
            Some(VolumeBasis::Consolidated) => RowBasis::Consolidated,
            Some(VolumeBasis::KrxOnly) => RowBasis::KrxOnly,
            Some(VolumeBasis::KrxAndNxt) => RowBasis::KrxAndNxt,
            Some(VolumeBasis::NxtOnly) => RowBasis::NxtOnly,
            None => RowBasis::Unstated,
        }
    }

    /// Contract string — `stock_data`'s code for a stated basis.
    const fn code(self) -> &'static str {
        match self {
            RowBasis::ExchangePrintsOnly => VolumeBasis::ExchangePrintsOnly.code(),
            RowBasis::Consolidated => VolumeBasis::Consolidated.code(),
            RowBasis::KrxOnly => VolumeBasis::KrxOnly.code(),
            RowBasis::KrxAndNxt => VolumeBasis::KrxAndNxt.code(),
            RowBasis::NxtOnly => VolumeBasis::NxtOnly.code(),
            RowBasis::Mixed => "MIXED",
            RowBasis::Unstated => "UNSTATED",
        }
    }

    /// The label the desk shows, verbatim.
    const fn text(self) -> &'static str {
        match self {
            RowBasis::ExchangePrintsOnly => "거래소 체결만(장외 제외)",
            RowBasis::Consolidated => "장내·장외 통합 체결",
            RowBasis::KrxOnly => "KRX 체결만(넥스트레이드 제외)",
            RowBasis::KrxAndNxt => "KRX·넥스트레이드 통합",
            RowBasis::NxtOnly => "넥스트레이드 체결만(KRX 제외)",
            RowBasis::Mixed => "거래량 기준이 다른 분봉이 섞임",
            RowBasis::Unstated => "거래량 기준 표기 없음(이 원천의 기준이 등록되지 않음)",
        }
    }
}

/// The stated basis of a live-cache minute, by where the collector fetched
/// its session (`stock_stream::live::session::{kr_division, us_exchange}`): a
/// US listing-exchange session (`PRE`/`REGULAR`/`AFTER`) from the KIS minute
/// endpoint of the REST tape (`kis-rest`), a KR session from its division
/// (`J` = KRX only, `UN` = KRX and NXT —
/// `stock_data::volume_basis::kis_kr_division_basis`); the US day market
/// (`BAQ`/`BAY`/`BAA`) is no source the table names.
fn live_minute_basis(market: MarketId, session: DisplaySession) -> RowBasis {
    match (market, session) {
        (MarketId::Us, DisplaySession::Day) => RowBasis::Unstated,
        (MarketId::Us, _) => RowBasis::of(market, Some(KIS_REST_SOURCE_ID)),
        (MarketId::Kr, _) => RowBasis::stated(kis_kr_division_basis(kr_division(session))),
    }
}

/// The quality a lake minute is served at: the label as written, except a
/// US `kis-rest` / `kis_overseas_minute` row or a KR `kis_domestic_minute_history`
/// row, whose quality is re-derived from its values
/// (`stock_data::volume_basis::effective_bar_quality` — the US rows written
/// before 2026-10-05 carry a blanket `DEGRADED` that only said the volume is
/// not the consolidated tape, which `basis` now states; a KR minute's
/// `DEGRADED` said only that its turnover was dropped).
fn lake_minute_quality(
    market: MarketId,
    source_id: Option<&str>,
    label: String,
    row: &Row,
) -> String {
    match (source_id, Quality::from_code(&label)) {
        (Some(source_id), Ok(quality)) => effective_bar_quality(
            market,
            source_id,
            quality,
            row.low,
            row.high,
            row.volume,
            row.turnover(),
        )
        .code()
        .to_string(),
        _ => label,
    }
}

/// `{code, text}` of every basis in `bases`, in [`RowBasis::ALL`] order.
fn volume_bases_json(bases: impl IntoIterator<Item = RowBasis>) -> Value {
    let seen: std::collections::BTreeSet<RowBasis> = bases.into_iter().collect();
    Value::Array(
        RowBasis::ALL
            .into_iter()
            .filter(|basis| seen.contains(basis))
            .map(|basis| json!({"code": basis.code(), "text": basis.text()}))
            .collect(),
    )
}

/// One intraday bar ready to serve.
#[derive(Clone, Debug)]
struct Minute {
    row: Row,
    trade_date: String,
    quality: String,
    session: Option<&'static str>,
    source: Source,
    /// What its volume counts.
    basis: RowBasis,
    complete: bool,
}

/// Groups time-ordered M1 bars into five-minute bars by their five-minute
/// window (`ts_ns` floored to 5 minutes — both markets' session opens and
/// time-zone offsets are whole hours or half hours, so windows align with
/// the clock). A window takes its first bar's open, the extremes, its last
/// bar's close, the summed volume and turnover (no turnover when a bar lacks
/// it), the highest revision and availability, the first non-`HEALTHY`
/// quality, the first bar's session and trade date, `LIVE` when any bar is
/// from the live cache, its minutes' volume basis (`MIXED` when they differ).
/// A completed M5 window needs all five consecutive,
/// completed M1 slots; one completed minute does not complete the M5 candle.
fn five_minute(bars: impl Iterator<Item = Minute>) -> Vec<Minute> {
    const WINDOW_NS: i64 = 300_000_000_000;
    const MINUTE_NS: i64 = 60_000_000_000;
    let mut out: Vec<Minute> = Vec::new();
    let mut slots: Vec<(usize, i64, bool)> = Vec::new();
    for bar in bars {
        let start = bar.row.ts_ns - bar.row.ts_ns.rem_euclid(WINDOW_NS);
        match out.last_mut() {
            Some(acc) if acc.row.ts_ns == start && acc.row.scale == bar.row.scale => {
                let slot = slots.last_mut().expect("one slot receipt per M5 window");
                slot.2 &= bar.row.ts_ns == slot.1 + MINUTE_NS
                    && acc.session == bar.session
                    && acc.trade_date == bar.trade_date;
                slot.0 += 1;
                slot.1 = bar.row.ts_ns;
                acc.row.high = acc.row.high.max(bar.row.high);
                acc.row.low = acc.row.low.min(bar.row.low);
                acc.row.close = bar.row.close;
                acc.row.volume += bar.row.volume;
                acc.row.turnover_raw = acc
                    .row
                    .turnover()
                    .zip(bar.row.turnover())
                    .map_or(NO_TURNOVER, |(a, b)| a + b);
                acc.row.available_ns = acc.row.available_ns.max(bar.row.available_ns);
                acc.row.revision = acc.row.revision.max(bar.row.revision);
                if acc.quality == "HEALTHY" && bar.quality != "HEALTHY" {
                    acc.quality = bar.quality;
                }
                if bar.source == Source::Live {
                    acc.source = Source::Live;
                }
                if acc.basis != bar.basis {
                    acc.basis = RowBasis::Mixed;
                }
                acc.complete &= bar.complete;
            }
            _ => {
                let mut first = bar;
                slots.push((1, first.row.ts_ns, first.row.ts_ns == start));
                first.row.ts_ns = start;
                out.push(first);
            }
        }
    }
    for (bar, (count, _, continuous)) in out.iter_mut().zip(slots) {
        bar.complete &= count == 5 && continuous;
    }
    out
}

/// Adds `symbol`'s rows of one committed `bars` partition (`month`, the regular session) that
/// `wanted` keeps (by start) to `by_ts` — the highest revision of each minute, labelled `LAKE`
/// with its source's quality and volume basis. The intraday answer's read and the forming daily
/// bar's ([`forming_daily`]).
fn add_lake_minutes(
    month: &Month,
    symbol: &str,
    market_id: MarketId,
    wanted: &dyn Fn(i64) -> bool,
    by_ts: &mut BTreeMap<i64, Minute>,
) {
    let tz = market_tz(market_id);
    for row in month.of(symbol) {
        if !wanted(row.ts_ns) {
            continue;
        }
        match by_ts.get(&row.ts_ns) {
            Some(kept) if kept.row.revision >= row.revision => {}
            _ => {
                let source_id = month
                    .sources
                    .get(usize::from(row.source))
                    .filter(|_| row.source != NO_SOURCE)
                    .map(String::as_str);
                let label = month
                    .qualities
                    .get(usize::from(row.quality))
                    .cloned()
                    .unwrap_or_default();
                by_ts.insert(
                    row.ts_ns,
                    Minute {
                        row,
                        trade_date: local_datetime(row.ts_ns, tz).format("%Y-%m-%d").to_string(),
                        quality: lake_minute_quality(market_id, source_id, label, &row),
                        // TODO(early-close): the chart reader holds no dated calendar, so a
                        // lake minute is sessioned on the standard hours — the US closing
                        // cross (16:00) is regular, an early-close day's 13:00 cross too, but
                        // a 13:01–15:59 row of that day would read as regular (the minute
                        // writer's dated close keeps such rows out).
                        session: session_at(market_id, row.ts_ns, false).map(DisplaySession::code),
                        source: Source::Lake,
                        basis: RowBasis::of(market_id, source_id),
                        complete: true,
                    },
                );
            }
        }
    }
}

/// One minute of the collector's live cache as served — its session's volume basis, `LIVE`,
/// forming while the collector says so. The intraday answer's merge and the forming daily bar's.
fn live_minute(b: &stock_stream::live::fetch::LiveBar, market_id: MarketId) -> Minute {
    Minute {
        row: Row {
            ts_ns: b.ts_ns,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
            turnover_raw: NO_TURNOVER,
            available_ns: b.received_ns,
            revision: 0,
            scale: b.price_scale,
            quality: 0,
            source: NO_SOURCE,
        },
        trade_date: b.trade_date.clone(),
        // The one KIS US minute quality rule: a cache minute carries no turnover, so it is
        // DEGRADED by it; what its volume counts is stated in `basis`.
        quality: if market_id == MarketId::Us {
            kis_minute_quality(b.low, b.high, b.volume, None)
                .code()
                .to_string()
        } else {
            "HEALTHY".to_string()
        },
        session: Some(b.session.code()),
        source: Source::Live,
        basis: live_minute_basis(market_id, b.session),
        complete: b.complete,
    }
}

fn market_id(market: &str) -> MarketId {
    if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// The session rule the `sessions[]` of an intraday answer follows.
const SESSION_RULE: &str = "봉 시작 시각(시장 현지) 기준 — 국장 PRE 08:00–08:49(NXT) · REGULAR 09:00–15:30(15:30 = 종가 단일가) · AFTER 15:31–19:59, \
미장 DAY 20:00–03:59 ET(주간거래, 다음 거래일) · PRE 04:00–09:29 · REGULAR 09:30–16:00(16:00 = 종가 동시호가, 조기 폐장일 13:00) · AFTER 16:01–19:59. \
정규장 봉 = lake(분봉 백필) 또는 수집기 캐시의 KRX(J)·상장 거래소, 장외 봉 = lake 장외 분봉(bars_ext: 분봉 백필의 지난 거래일 → \
bars_rest_ext: 수집기 REST 테이프의 오늘, 수집기 창 안만) 또는 수집기 캐시(국장 통합 UN, 미장 상장 거래소·주간거래 거래소) — \
장외 봉은 러너 판단에 들어가지 않는다";

#[allow(clippy::too_many_arguments)]
fn read_intraday(
    reads: &InstrumentReads,
    inst: &Instrument,
    tf: Tf,
    limit: usize,
    ext: bool,
    before: Option<i64>,
    avwap_anchor: Option<i64>,
    flow: Option<&FlowLake>,
) -> Answer {
    // Each reader's share of a slow intraday chart (`blocking::Parts`).
    let mut timing = crate::surface_http::blocking::Parts::new(
        "chart.read_intraday",
        format!("{}:{}", inst.market, inst.symbol),
    );
    timing.note("tf", json!(tf.code()));
    timing.note("limit", json!(limit));
    timing.note("ext", json!(ext));
    timing.note("before", json!(before));
    let lake = lake_root(reads.root());
    let market = market_key(inst.market);
    let market_id = market_id(market);
    // An older page: only the bars that start before the cursor, from the
    // trading days up to the cursor's (a minute's partition is its
    // market-local trading day — `stock_domain::lake::bars_partition`).
    let before_ns = before.map(|s| s.saturating_mul(1_000_000_000));
    let newest_day: Option<String> =
        before_ns.and_then(|ns| local_date(market, ns.saturating_sub(1)));
    let wanted = |ts_ns: i64| before_ns.is_none_or(|b| ts_ns < b);
    // No M5 writer yet: five-minute bars are the lake's M1 bars grouped by
    // their five-minute window (open = first, high = max, low = min, close =
    // last, volume and turnover summed) — the same bars, a coarser grain.
    let derive_m5 = tf == Tf::M5 && !intraday_available(&lake, market, Tf::M5);
    let read_tf = if derive_m5 { Tf::M1 } else { tf };
    let grain = if derive_m5 { 5 } else { 1 };
    let path = format!("{LAKE_ROOT}/{}", prefix(market, read_tf.code()));
    let name = match (tf, derive_m5) {
        (Tf::M1, _) => "lake_bars_m1",
        (_, true) => "lake_bars_m1_as_m5",
        _ => "lake_bars_m5",
    };
    let tz = market_tz(market_id);
    let listed = intraday_listing(&lake, BARS_DATASET, market, read_tf);
    timing.mark("listing");
    let listing = match listed {
        Ok(listing) => listing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            return Err(Refused::Unavailable(format!(
                "lake 분봉 폴더를 읽을 수 없음 — {error}"
            )));
        }
    };
    let mut unread: Vec<String> = Vec::new();
    let mut read_parts: Vec<String> = Vec::new();
    let mut schemas: Vec<String> = Vec::new();
    let mut by_ts: BTreeMap<i64, Minute> = BTreeMap::new();
    // The trading days a page may read, newest first.
    let days: Vec<&DayPartitions> = listing
        .iter()
        .filter(|(day, _)| {
            newest_day
                .as_deref()
                .is_none_or(|newest| label_of(day) <= newest)
        })
        .collect();
    let mut cold_left = INTRADAY_COLD_PER_PAGE;
    // Days read (a prefix of `days`).
    let mut days_read = 0usize;
    for (day, parts) in days.iter().copied() {
        if before.is_none() && days_read >= INTRADAY_PARTITIONS {
            break;
        }
        if before.is_some() {
            let cold = parts.iter().any(|(partition, generation)| {
                !reads
                    .intraday()
                    .holds(BARS_DATASET, partition, *generation, &inst.symbol)
            });
            if cold {
                if cold_left == 0 {
                    break;
                }
                cold_left -= 1;
            }
        }
        days_read += 1;
        for (partition, generation) in parts {
            match reads.intraday().get_or_load(
                &lake,
                BARS_DATASET,
                partition,
                *generation,
                &inst.symbol,
            ) {
                Ok(Some(month)) => {
                    if !schemas.contains(&month.schema) {
                        schemas.push(month.schema.clone());
                    }
                    unread.extend(month.quarantined.iter().map(|q| format!("{day}: {q}")));
                    add_lake_minutes(&month, &inst.symbol, market_id, &wanted, &mut by_ts);
                }
                Ok(None) => {}
                Err(why) => unread.push(format!("{day}: {why}")),
            }
        }
        read_parts.push(day.clone());
        if by_ts.len() >= (limit + MA_WINDOWS[MA_WINDOWS.len() - 1]) * grain {
            break;
        }
    }
    timing.mark("partitions");
    timing.note("days_read", json!(days_read));
    // The extended-session minutes over the trading days the regular read
    // covered: the provider backfill's (`bars_ext`, whole days), then the
    // collector's REST tape's (`bars_rest_ext`, today's, inside its window).
    // Older trading days the page did not read (it stopped on its need, the
    // first page's ceiling or an older page's cold budget).
    let days_left = days_read < days.len();
    // ⑩ The collector's REST tape of the regular session (`bars_rest`) over the same days, always
    // (a desk-shown or searched instrument has its minutes there, not in `bars`); then, with
    // `ext`, the extended sessions'. A minute already held stays (`bars` first).
    let oldest = read_parts.last().map(|day| label_of(day));
    let datasets: &[&'static str] = if ext {
        &[BARS_REST_DATASET, BARS_EXT_DATASET, BARS_REST_EXT_DATASET]
    } else {
        &[BARS_REST_DATASET]
    };
    let ext_reads = read_extended(
        reads,
        &lake,
        inst,
        (datasets, market, read_tf),
        (oldest, newest_day.as_deref(), before_ns),
        &mut by_ts,
        &mut schemas,
    );
    timing.mark("extended");
    let ext_rows = |dataset: &str| {
        ext_reads
            .iter()
            .filter(|read| read.dataset == dataset)
            .map(|read| read.rows)
            .sum::<usize>()
    };
    // The live cache: the minutes the lake does not hold (today's, the US day
    // market's). A minute the lake holds — in either dataset — is the lake's.
    let (cached, cache_file) = reads.live_minutes(market_id, &inst.symbol);
    timing.mark("live_minutes");
    // The newest trading day the cache holds a minute of (an older page reads
    // none of them, but a cut before it is still a cut).
    let live_newest: Option<String> = cached.iter().map(|bar| bar.bar.trade_date.clone()).max();
    let mut live_rows = 0usize;
    for bar in cached {
        let session = bar.bar.session;
        if !ext && session.is_extended() {
            continue;
        }
        if by_ts.contains_key(&bar.bar.ts_ns) || !wanted(bar.bar.ts_ns) {
            continue;
        }
        live_rows += 1;
        by_ts.insert(bar.bar.ts_ns, live_minute(&bar.bar, market_id));
    }
    let total_seen = by_ts.len();
    timing.mark("live_merge");
    // The daily view's basis (module notes, "Price basis of the minutes"):
    // each session's minutes by the session's multiple, before the
    // five-minute grouping (a window never spans two sessions).
    let mut price_basis = intraday_basis::MinuteBasis::of(
        reads,
        &lake,
        market,
        &inst.symbol,
        by_ts.values().map(|m| m.trade_date.as_str()),
    );
    price_basis.apply(by_ts.values_mut());
    timing.mark("minute_basis");
    // The CVD pane's approximate sign of each minute, on its price basis, before the grouping.
    let signed = cvd::sign_minutes(by_ts.values());
    timing.mark("sign_minutes");
    let series: Vec<Minute> = if derive_m5 {
        five_minute(by_ts.into_values())
    } else {
        by_ts.into_values().collect()
    };
    timing.mark("series");
    let from = series.len().saturating_sub(limit);
    // Paging: older bars exist when the read holds bars before the served
    // ones (the overlays' warm-up) or older trading days are left unread.
    let has_older = from > 0 || days_left;
    let older_cursor: Option<i64> = if !has_older {
        None
    } else if let Some(first) = series.get(from) {
        Some(first.row.ts_ns.div_euclid(1_000_000_000))
    } else {
        // Nothing served (an older page's cold budget ran out before a bar
        // of the instrument): the start of the oldest day read, so the next
        // page moves on.
        read_parts
            .last()
            .and_then(|day| day_start_s(market_id, label_of(day)))
    }
    // A cursor that does not move back is no page.
    .filter(|cursor| before.is_none_or(|b| *cursor < b));
    // Why `older_cursor` is null: nothing older is left, or the fallback cursor (the oldest
    // day read) cannot be made or does not move back.
    let older_reason = if !has_older {
        blank::not_applicable(
            "더 앞선 분봉 없음 — 이 쪽이 읽은 가장 오래된 분봉부터이고 남은 거래일 없음",
        )
    } else if read_parts
        .last()
        .and_then(|day| day_start_s(market_id, label_of(day)))
        .is_none()
    {
        blank::unjudgeable(
            "읽은 거래일의 시작 시각을 정할 수 없어 다음 쪽 커서 없음",
            "lake 분봉 파티션 거래일",
            "시작 시각 없음",
        )
    } else {
        blank::not_applicable(
            "다음 쪽 커서(가장 오래 읽은 거래일의 시작)가 이 커서보다 앞으로 가지 않음 — 앞 쪽 없음",
        )
    };
    let has_older = has_older && older_cursor.is_some();
    let newest_known = listing
        .first()
        .map(|(day, _)| label_of(day).to_string())
        .into_iter()
        .chain(live_newest)
        .max();
    let placed = price_basis.place(&series, from, has_older, newest_known.as_deref());
    let mut rows: Vec<Value> = Vec::with_capacity(series.len() - from);
    let mut labels: Vec<String> = Vec::with_capacity(series.len() - from);
    let mut sessions: Vec<Value> = Vec::with_capacity(series.len() - from);
    let mut sources: Vec<&'static str> = Vec::with_capacity(series.len() - from);
    let mut bases: Vec<&'static str> = Vec::with_capacity(series.len() - from);
    let mut stamps: Vec<i64> = Vec::with_capacity(series.len() - from);
    for m in &series[from..] {
        let local = local_datetime(m.row.ts_ns, tz);
        let minute = local.format("%H:%M").to_string();
        labels.push(format!("{} {minute}", m.trade_date));
        sessions.push(m.session.map_or(Value::Null, |s| json!(s)));
        sources.push(m.source.code());
        bases.push(m.basis.code());
        stamps.push(m.row.ts_ns.div_euclid(1_000_000_000));
        let r = &m.row;
        let scale = i64::from(r.scale);
        rows.push(json!([
            m.trade_date,
            minute,
            decimal(r.open, scale),
            decimal(r.high, scale),
            decimal(r.low, scale),
            decimal(r.close, scale),
            r.volume,
            r.turnover().map(|t| decimal(t, scale)),
            m.quality
        ]));
    }
    let forming_last = series.last().is_some_and(|m| !m.complete);
    let plain: Vec<Row> = series.iter().map(|m| m.row).collect();
    let complete: Vec<bool> = series.iter().map(|m| m.complete).collect();
    let rows_blank = if !rows.is_empty() {
        None
    } else if listing.is_empty() && cache_file.status != SourceStatus::Ok {
        Some(intraday_blank(market, tf))
    } else {
        Some(format!(
            "lake {}·수집기 캐시에 이 종목({}) 행 없음 — 종목을 열어 두면 수집기가 받아 온다",
            tf.code(),
            inst.symbol
        ))
    };
    let received = series.iter().map(|m| m.row.available_ns).max();
    let (status, reason) = if listing.is_empty() {
        (SourceStatus::Missing, Some(intraday_blank(market, tf)))
    } else if !unread.is_empty() {
        (
            SourceStatus::Unreadable,
            Some(format!(
                "읽지 못한 파티션·파일 {}건 — 그 봉은 빠져 있음",
                unread.len()
            )),
        )
    } else {
        (SourceStatus::Ok, None)
    };
    let mut overlays_value = if rows.is_empty() {
        Value::Null
    } else {
        completed_overlays_on(
            &plain,
            &complete,
            from,
            &labels,
            tf,
            if derive_m5 {
                "FIVE_CONSECUTIVE_COMPLETED_M1_SLOTS"
            } else {
                "LAKE_COMMIT_OR_LIVE_COMPLETE_FLAG"
            },
            None,
            None,
            None,
            placed.basis_from,
            0,
            avwap_anchor,
        )
    };
    timing.mark("place_rows_overlays");
    // The session VWAP (`vwap::session_overlay`): each trade date's regular-session bars, which
    // the overlays above do not see by session.
    if let Some(overlays) = overlays_value.as_object_mut()
        && overlays.contains_key("vwap")
    {
        overlays.insert(
            "vwap".into(),
            vwap::session_overlay(&series, from, placed.basis_from, tf),
        );
        timing.mark("vwap");
    }
    // The CVD pane (`cvd`): each bar's delta, measured where the socket carried it whole.
    if let Some(overlays) = overlays_value.as_object_mut() {
        overlays.insert(
            "cvd".into(),
            cvd::intraday_overlay(&cvd::Intraday {
                series: &series,
                signed: &signed,
                from,
                basis_from: placed.basis_from,
                tf,
                market: market_id,
                symbol: &inst.symbol,
                flow: flow.map(|lake| (lake, reads.flow_cache())),
                now_ns: setups::wall_ns().unwrap_or(i64::MAX),
            }),
        );
        timing.mark("cvd");
    }
    // The volume profile's window (`volume_profile`: the last PROFILE_LOOKBACK
    // completed bars, as `completed_overlays_on` keeps them) says what its volume
    // counts, as the bars do.
    if let Some(profile) = overlays_value
        .get_mut("volume_profile")
        .and_then(Value::as_object_mut)
    {
        let kept: Vec<RowBasis> = series
            .iter()
            .zip(&complete)
            .filter_map(|(m, done)| done.then_some(m.basis))
            .collect();
        let window = &kept[kept.len().saturating_sub(PROFILE_LOOKBACK)..];
        profile.insert(
            "volume_bases".into(),
            volume_bases_json(window.iter().copied()),
        );
    }
    let volume_bases = volume_bases_json(series[from..].iter().map(|m| m.basis));
    let timeframes = timeframes(&lake, market, cache_file.status == SourceStatus::Ok);
    let mut data = json!({
            "market": inst.market,
            "symbol": inst.symbol,
            "tf": tf.code(),
            "basis": "COMMITTED_INTRADAY_BAR",
            "timezone": tz.name(),
            "columns": INTRADAY_COLUMNS,
            "rows": if rows.is_empty() { Value::Null } else { Value::Array(rows) },
            "rows_blank_reason": rows_blank,
            "sessions": sessions,
            "row_sources": sources,
            "row_volume_basis": bases,
            "volume_bases": volume_bases,
            "row_ts": stamps,
            "forming_last": forming_last,
            "row_complete": complete[from..],
            "session_rule": SESSION_RULE,
            "extended": {
                "included": ext,
                "lake_rows": ext_rows(BARS_EXT_DATASET),
                "rest_rows": ext_rows(BARS_REST_EXT_DATASET),
                "live_rows": live_rows,
            },
            // ⑩ Regular-session minutes the REST tape filled (`bars_rest`).
            "rest_rows": ext_rows(BARS_REST_DATASET),
            "completeness": "COMPLETE",
            "pending_months": [],
            "completeness_blank_reason": null,
            "bar_count": labels.len(),
            "total_count": total_seen,
            "last_trade_date": labels.last().map(|l| l[..10].to_string()),
            "as_of": null,
            "as_of_blank_reason": "분봉 — 봉 시작 시각(시장 현지)만",
            "received_at": received.and_then(|ns| rfc3339_micros(ns.div_euclid(1_000))),
            "months_read": read_parts
                .iter()
                .cloned()
                .chain(ext_reads.iter().flat_map(|read| read.days.iter().cloned()))
                .collect::<Vec<_>>(),
            "unread": unread
                .iter()
                .cloned()
                .chain(ext_reads.iter().flat_map(|read| read.unread.iter().cloned()))
                .collect::<Vec<_>>(),
            "schema_versions": schemas,
            "id_schemes": [],
            "timeframes": timeframes,
            "overlays": overlays_value,
            "before": before,
            "has_older": has_older,
            "older_cursor": older_cursor,
    });
    price_basis.insert_into(&mut data, placed, series.get(from));
    // Why the page holds no minute (`rows_blank_reason`'s cause, coded): the reason of every
    // cell an empty page leaves blank.
    let empty_page = if listing.is_empty() && cache_file.status != SourceStatus::Ok {
        blank::not_ready(intraday_blank(market, tf), None, None, "")
    } else if !unread.is_empty() {
        blank::error(
            format!(
                "읽지 못한 분봉 파티션·파일 {}건 — 이 종목 분봉이 그 안에 있었다면 빠져 있음",
                unread.len()
            ),
            name,
            &unread.join("; "),
            None,
        )
    } else if before.is_some() && has_older {
        blank::not_ready(
            "이 쪽에서 읽을 거래일 한도를 다 써 비어 있음 — 다음 쪽(older_cursor)에서 이어 읽음",
            None,
            None,
            "",
        )
    } else if before.is_some() {
        blank::not_applicable("이 커서보다 앞선 분봉 없음 — 저장된 가장 오래된 분봉까지 받음")
    } else {
        blank::not_ready(
            format!(
                "lake {}·수집기 캐시에 이 종목({}) 분봉 없음 — 종목을 열어 두면 수집기가 받아 온다",
                tf.code(),
                inst.symbol
            ),
            None,
            None,
            "",
        )
    };
    blank::reason_nulls(&mut data, |key: &str| match key {
        "last_trade_date" | "overlays" => empty_page.clone(),
        "received_at" if series.is_empty() => empty_page.clone(),
        "received_at" => blank::unjudgeable(
            "받은 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            "lake 분봉 available_at·수집기 received_ns",
            "범위 밖",
        ),
        "before" => blank::not_applicable("첫 쪽 — 요청에 before 커서 없음(가장 새 분봉부터)"),
        "older_cursor" => older_reason.clone(),
        _ => unstated("ui.instrument_chart.v1", key),
    });
    Ok((
        data,
        [
            SourceFile {
                name,
                path,
                mtime: None,
                status,
                blank_reason: reason,
            },
            cache_file,
        ]
        .into_iter()
        .chain(ext_reads.into_iter().map(|read| read.file))
        .collect(),
    ))
}

/// What [`read_extended`] read.
struct ExtendedRead {
    /// The dataset read.
    dataset: &'static str,
    /// Rows it added.
    rows: usize,
    /// `<dataset>/<day>` of every partition day read.
    days: Vec<String>,
    /// The partitions and files it could not read.
    unread: Vec<String>,
    /// Its source entry.
    file: SourceFile,
}

/// Adds the minutes of `inst` from each of `datasets`, in that order — the provider backfill's
/// `bars_ext` (`stock_domain::lake::bars_ext_partition`), the REST tape's
/// `bars_rest_ext` (`stock_stream::tape`, "Extended sessions") or its regular
/// session's `bars_rest` (⑩, rows labelled [`Source::LakeRest`]) —
/// to `by_ts`, over the trading days from `oldest` (the oldest day the regular
/// read covered; none = no day to align to, nothing read) — on an older page
/// through `newest` (the cursor's day) and only the bars that start before
/// `before_ns`. A row's session is
/// its start's (`stock_data::volume_basis::extended_session_of`), its quality
/// and volume basis its source's, as a regular lake row's; a minute `by_ts`
/// already holds stays (the regular dataset's, or the dataset read before).
///
/// The datasets' day listings, then every partition of every dataset and day, are read on up to
/// [`INTRADAY_READERS`] threads ([`load_parallel`]) and merged in the order a single reader would
/// read them (dataset, then day newest first, then partition), so the answer is a sequential
/// read's (2026-10-30: one thread read ~100 partitions one after another — the REST tapes' 16
/// hash buckets a day of each — 0.4–1.6 s of a cold first page).
fn read_extended(
    reads: &InstrumentReads,
    lake: &Path,
    inst: &Instrument,
    (datasets, market, tf): (&[&'static str], &str, Tf),
    (oldest, newest, before_ns): (Option<&str>, Option<&str>, Option<i64>),
    by_ts: &mut BTreeMap<i64, Minute>,
    schemas: &mut Vec<String>,
) -> Vec<ExtendedRead> {
    // The days a page reads (none without a regular day to align to): the other days'
    // `CURRENT`s are not read.
    let in_page = |day: &str| {
        oldest.is_some_and(|oldest| {
            label_of(day) >= oldest && newest.is_none_or(|n| label_of(day) <= n)
        })
    };
    let listings = load_parallel(datasets, |dataset| {
        intraday_listing_where(lake, dataset, market, tf, &in_page)
    });
    let mut planned: Vec<(ExtendedRead, Vec<DayPartitions>)> = Vec::with_capacity(datasets.len());
    for (dataset, listing) in datasets.iter().copied().zip(listings) {
        let mut read = extended_read(dataset, market, tf);
        let listing = match listing {
            Ok(listing) => listing,
            Err(error) => {
                read.file.status = if error.kind() == std::io::ErrorKind::NotFound {
                    SourceStatus::Missing
                } else {
                    SourceStatus::Unreadable
                };
                read.file.blank_reason = Some(format!(
                    "lake 분봉({dataset}) 폴더 없음·읽기 실패 ({error})"
                ));
                planned.push((read, Vec::new()));
                continue;
            }
        };
        if oldest.is_none() {
            read.file.status = SourceStatus::Missing;
            read.file.blank_reason = Some(format!(
                "읽은 정규장 분봉 거래일이 없어 {dataset} 분봉을 맞출 날이 없음"
            ));
            planned.push((read, Vec::new()));
            continue;
        }
        planned.push((read, listing));
    }
    let loaded = {
        let jobs: Vec<(&'static str, &str, u64)> = planned
            .iter()
            .flat_map(|(read, days)| {
                days.iter().flat_map(move |(_, parts)| {
                    parts.iter().map(move |(partition, generation)| {
                        (read.dataset, partition.as_str(), *generation)
                    })
                })
            })
            .collect();
        load_parallel(&jobs, |job| {
            let (dataset, partition, generation) = *job;
            reads
                .intraday()
                .get_or_load(lake, dataset, partition, generation, &inst.symbol)
        })
    };
    let mut loaded = loaded.into_iter();
    let market_id = market_id(market);
    let tz = market_tz(market_id);
    let mut out = Vec::with_capacity(planned.len());
    for (mut read, days) in planned {
        let dataset = read.dataset;
        let source = if dataset == BARS_REST_DATASET {
            Source::LakeRest
        } else {
            Source::Lake
        };
        for (day, parts) in &days {
            for _ in parts {
                // One result per job, the jobs being these partitions in this order.
                let result = loaded
                    .next()
                    .unwrap_or_else(|| Err("읽기 결과 없음".to_string()));
                match result {
                    Ok(Some(month)) => {
                        if !schemas.contains(&month.schema) {
                            schemas.push(month.schema.clone());
                        }
                        read.unread.extend(
                            month
                                .quarantined
                                .iter()
                                .map(|q| format!("{dataset}/{day}: {q}")),
                        );
                        for row in month.of(&inst.symbol) {
                            if by_ts.contains_key(&row.ts_ns)
                                || before_ns.is_some_and(|b| row.ts_ns >= b)
                            {
                                continue;
                            }
                            let start_s =
                                u32::from(local_minute(row.ts_ns, tz).minutes_since_midnight())
                                    * 60;
                            // `bars_rest` is the regular session's tape (⑩): its rows are
                            // regular minutes. `extended_session_of` is for rows known to be
                            // outside it (it calls everything from the open AFTER) — the
                            // extended datasets only (DESK-1101 P0-12 follow-up: the regular
                            // tape's minutes were drawn as after-market).
                            let session = if source == Source::LakeRest {
                                DisplaySession::Regular
                            } else {
                                match extended_session_of(market_id, start_s) {
                                    MinuteSession::Pre => DisplaySession::Pre,
                                    MinuteSession::Regular => DisplaySession::Regular,
                                    MinuteSession::After => DisplaySession::After,
                                }
                            };
                            let source_id = month
                                .sources
                                .get(usize::from(row.source))
                                .filter(|_| row.source != NO_SOURCE)
                                .map(String::as_str);
                            let label = month
                                .qualities
                                .get(usize::from(row.quality))
                                .cloned()
                                .unwrap_or_default();
                            by_ts.insert(
                                row.ts_ns,
                                Minute {
                                    row,
                                    trade_date: local_datetime(row.ts_ns, tz)
                                        .format("%Y-%m-%d")
                                        .to_string(),
                                    quality: lake_minute_quality(market_id, source_id, label, &row),
                                    session: Some(session.code()),
                                    source,
                                    basis: RowBasis::of(market_id, source_id),
                                    complete: true,
                                },
                            );
                            read.rows += 1;
                        }
                    }
                    Ok(None) => {}
                    Err(why) => read.unread.push(format!("{dataset}/{day}: {why}")),
                }
            }
            read.days.push(format!("{dataset}/{day}"));
        }
        if !read.unread.is_empty() {
            read.file.status = SourceStatus::Unreadable;
            read.file.blank_reason = Some(format!(
                "읽지 못한 장외 분봉 파티션·파일 {}건 — 그 봉은 빠져 있음",
                read.unread.len()
            ));
        }
        out.push(read);
    }
    out
}

/// The empty [`ExtendedRead`] of `dataset` (its source entry, status `OK`).
fn extended_read(dataset: &'static str, market: &str, tf: Tf) -> ExtendedRead {
    let name = match (dataset, tf) {
        (BARS_REST_EXT_DATASET, Tf::M5) => "lake_bars_rest_ext_m5",
        (BARS_REST_EXT_DATASET, _) => "lake_bars_rest_ext_m1",
        (BARS_REST_DATASET, Tf::M5) => "lake_bars_rest_m5",
        (BARS_REST_DATASET, _) => "lake_bars_rest_m1",
        (_, Tf::M5) => "lake_bars_ext_m5",
        _ => "lake_bars_ext_m1",
    };
    ExtendedRead {
        dataset,
        rows: 0,
        days: Vec::new(),
        unread: Vec::new(),
        file: SourceFile {
            name,
            path: format!("{LAKE_ROOT}/{dataset}/market={market}/tf={}", tf.code()),
            mtime: None,
            status: SourceStatus::Ok,
            blank_reason: None,
        },
    }
}

/// Threads one page's intraday partition reads share at most ([`load_parallel`]): each read is a
/// few small file opens and one instrument's pages of one file, so the threads wait on the disk
/// as much as they compute; a cold page with the extended sessions reads ~100 partitions
/// (2026-10-30).
const INTRADAY_READERS: usize = 8;

/// `load` of each of `jobs`, on up to [`INTRADAY_READERS`] scoped threads, the results in the
/// jobs' order. A panic in a load is a panic of the caller, as a sequential read's would be.
fn load_parallel<J: Sync, R: Send>(jobs: &[J], load: impl Fn(&J) -> R + Sync) -> Vec<R> {
    let workers = jobs.len().min(INTRADAY_READERS);
    if workers <= 1 {
        return jobs.iter().map(load).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(job) = jobs.get(at) else {
                            break;
                        };
                        mine.push((at, load(job)));
                    }
                    mine
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    let mut slots: Vec<Option<R>> = std::iter::repeat_with(|| None).take(jobs.len()).collect();
    for (at, result) in done {
        slots[at] = Some(result);
    }
    slots
        .into_iter()
        .map(|slot| slot.expect("every job is loaded once"))
        .collect()
}

/// The last completed daily bar of each of `symbols` in `market`, from the
/// month index: `symbol → (close as a decimal string, its trade date)`. A
/// symbol whose newest months are not warm yet, or that has no bar, is left
/// out (the caller says why). At most [`SYNC_MONTHS`] cold month is decoded
/// per symbol, as a chart request would.
pub fn last_closes(
    reads: &InstrumentReads,
    market: &str,
    symbols: &[String],
) -> BTreeMap<String, (String, String)> {
    let lake = lake_root(reads.root());
    let market = market_key(market);
    let Ok(listing) = scan(&lake, market) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for symbol in symbols {
        let found = reads.index().find(&lake, market, symbol, &listing, 1);
        if !found.pending.is_empty() || !found.unread.is_empty() {
            // A newer month is not decoded (or not readable): no "last" close.
            continue;
        }
        let last = found
            .months
            .iter()
            .flat_map(|(_, month)| month.of(symbol).iter())
            .max_by(|a, b| a.ts_ns.cmp(&b.ts_ns).then(a.revision.cmp(&b.revision)));
        if let Some(row) = last
            && let Some(day) = local_date(market, row.ts_ns)
        {
            out.insert(
                symbol.clone(),
                (decimal(row.close, i64::from(row.scale)), day),
            );
        }
    }
    out
}

/// One completed daily bar as the desk's marks and 52-week range read it ([`daily_tail_listed`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DailyClose {
    /// The market-local trade date, `YYYY-MM-DD`.
    pub day: String,
    /// High, low and close at `scale`.
    pub high: i64,
    pub low: i64,
    pub close: i64,
    pub scale: u8,
    /// When the bar became knowable (the lake row's `available_ns`).
    pub available_ns: i64,
    /// The lake row's revision (the highest knowable of its day).
    pub revision: u32,
    /// The lake row's `source_id`, when the month names it.
    pub source_id: Option<String>,
}

/// The `D1` month folders of `market`'s lake, newest first, with each one's current generation —
/// what [`daily_tail_listed`] looks a symbol up in. One listing serves every symbol of one answer:
/// it opens each month's pointer file, so a per-symbol listing over a 1,000-row list was 30,000
/// file opens (2026-10-27: the desk's runner rows read for 5–8 minutes).
pub(crate) fn d1_listing(reads: &InstrumentReads, market: &str) -> Result<D1Listing, String> {
    d1_listing_in(&lake_root(reads.root()), market)
}

/// [`d1_listing`] of the canonical lake `lake`.
pub(crate) fn d1_listing_in(lake: &Path, market: &str) -> Result<D1Listing, String> {
    scan(lake, market_key(market))
        .map_err(|error| format!("lake 일봉 폴더를 읽을 수 없음 — {error}"))
}

/// [`d1_listing`]'s answer: `(month folder, current generation)`.
pub(crate) type D1Listing = Vec<(String, Option<u64>)>;

/// The last `sessions` completed daily bars of `symbol` in `market` knowable at `now_ns`, oldest
/// first, over `listing` ([`d1_listing`] of the same market) — the highest revision of each day,
/// from the month index ([`D1Index::find`], at most [`SYNC_MONTHS`] cold month decoded on the
/// request, the rest warmed behind it). `Err` = a month the bars need is not decoded yet or does
/// not read: the caller says so, never a shorter range that looks whole.
pub(crate) fn daily_tail_listed(
    reads: &InstrumentReads,
    market: &str,
    symbol: &str,
    sessions: usize,
    now_ns: i64,
    listing: &[(String, Option<u64>)],
) -> Result<Vec<DailyClose>, String> {
    daily_tail_sync(
        reads,
        market,
        symbol,
        sessions,
        now_ns,
        listing,
        SYNC_MONTHS,
    )
}

/// [`daily_tail_listed`] over the months the index holds only — no month decoded on the request,
/// one not held yet is `Err` "데우는 중" (and starts the warmer). The candidate ledger's marks
/// (`runtime::display::Book::cached_daily`): a list of hundreds of rows must not become the
/// warmer (2026-11-04 08:00 KST: the first KR ledger after the install took 50–59 s).
pub(crate) fn daily_tail_held(
    reads: &InstrumentReads,
    market: &str,
    symbol: &str,
    sessions: usize,
    now_ns: i64,
    listing: &[(String, Option<u64>)],
) -> Result<Vec<DailyClose>, String> {
    daily_tail_sync(reads, market, symbol, sessions, now_ns, listing, 0)
}

fn daily_tail_sync(
    reads: &InstrumentReads,
    market: &str,
    symbol: &str,
    sessions: usize,
    now_ns: i64,
    listing: &[(String, Option<u64>)],
    sync: usize,
) -> Result<Vec<DailyClose>, String> {
    let lake = lake_root(reads.root());
    let market = market_key(market);
    let found = reads
        .index()
        .find_sync(&lake, market, symbol, listing, sessions, sync);
    if !found.pending.is_empty() && found.unread.is_empty() {
        reads.index().spawn_warm(lake.clone(), market);
    }
    tail_of(&found, market, symbol, sessions, now_ns).map(|(rows, _)| rows)
}

/// The last `sessions` completed bars of `symbol` the months of `found` hold knowable at
/// `now_ns`, oldest first, with the earliest `available_ns` after `now_ns` among the rows it left
/// out (`None` = none: the answer holds until a commit moves a month). `Err` = a month unread or
/// not decoded yet.
fn tail_of(
    found: &Found,
    market: &'static str,
    symbol: &str,
    sessions: usize,
    now_ns: i64,
) -> Result<(Vec<DailyClose>, Option<i64>), String> {
    if !found.unread.is_empty() {
        return Err(format!(
            "읽지 못한 일봉 월 파티션 — {}",
            found.unread.join("; ")
        ));
    }
    if !found.pending.is_empty() {
        return Err(format!(
            "일봉 월 색인을 데우는 중 — {} 아직 안 읽음",
            found.pending.join(", ")
        ));
    }
    let mut later: Option<i64> = None;
    let mut by_ts: BTreeMap<i64, (Row, Option<String>)> = BTreeMap::new();
    for (_, month) in &found.months {
        for row in month.of(symbol) {
            if row.available_ns > now_ns {
                later = Some(later.map_or(row.available_ns, |l| l.min(row.available_ns)));
                continue;
            }
            match by_ts.get(&row.ts_ns) {
                Some((kept, _)) if kept.revision >= row.revision => {}
                _ => {
                    let source = month
                        .sources
                        .get(usize::from(row.source))
                        .filter(|_| row.source != NO_SOURCE)
                        .cloned();
                    by_ts.insert(row.ts_ns, (row, source));
                }
            }
        }
    }
    let rows: Vec<DailyClose> = by_ts
        .into_values()
        .filter_map(|(row, source_id)| {
            Some(DailyClose {
                day: local_date(market, row.ts_ns)?,
                high: row.high,
                low: row.low,
                close: row.close,
                scale: row.scale,
                available_ns: row.available_ns,
                revision: row.revision,
                source_id,
            })
        })
        .collect();
    Ok((rows[rows.len().saturating_sub(sessions)..].to_vec(), later))
}

/// The newest months of a market's `D1` listing a once-per-generation book reads
/// ([`each_daily_tail`]): 9 months hold at least 8 whole ones — about 168 sessions, past the
/// 120 bars the ATR reads (`runtime::display::ATR_SESSIONS`).
pub(crate) const BOOK_MONTHS: usize = 9;

/// One month of [`each_daily_tail`]'s window: held, or `(pending, why)`.
type HeldMonth = Result<Arc<Month>, (bool, String)>;

/// Every instrument of the newest [`BOOK_MONTHS`] months of `listing` (one market's
/// [`d1_listing`]) with its last `sessions` completed daily bars knowable at `now_ns` — what
/// [`daily_tail_listed`] gives one name, for a book built once per listing
/// (`analysis::d1_facts`): the months are held first — each decoded now, or waited for while
/// another reader decodes it ([`D1Index::find_window`]) — so no name is `pending` on a month the
/// warmer had not reached, and each name walks them newest first until it holds `sessions` bars
/// (as [`D1Index::find`]; a name with fewer bars in these months is read on those). `each` gets
/// the instrument, its tail or why none, and the earliest `available_ns` after `now_ns` among the
/// rows it left out. Returns the months read (diagnostics).
pub(crate) fn each_daily_tail(
    index: &D1Index,
    lake: &Path,
    market: &str,
    listing: &[(String, Option<u64>)],
    sessions: usize,
    now_ns: i64,
    mut each: impl FnMut(&str, Result<Vec<DailyClose>, String>, Option<i64>),
) -> usize {
    let market = market_key(market);
    let window: Vec<&(String, Option<u64>)> = listing
        .iter()
        .filter(|(_, generation)| generation.is_some())
        .take(BOOK_MONTHS)
        .collect();
    // Each month held once: `Ok` = the month, `Err((pending, why))`.
    let held: Vec<(String, HeldMonth)> = window
        .iter()
        .map(|(month, generation)| {
            let one = [(month.clone(), *generation)];
            let found = index.find_window(lake, market, &one, 1);
            let state = match found.months.into_iter().next() {
                Some((_, held)) => Ok(held),
                None => match found.unread.into_iter().next() {
                    Some(why) => Err((false, why)),
                    None => Err((true, month.clone())),
                },
            };
            (month.clone(), state)
        })
        .collect();
    let mut names: BTreeSet<Arc<str>> = BTreeSet::new();
    for (_, state) in &held {
        if let Ok(month) = state {
            names.extend(month.index.keys().cloned());
        }
    }
    for name in &names {
        let name: &str = name;
        let mut found = Found {
            months: Vec::new(),
            pending: Vec::new(),
            unread: Vec::new(),
        };
        let mut bars = 0usize;
        for (month, state) in &held {
            match state {
                Ok(held) => {
                    bars += held.of(name).len();
                    found
                        .unread
                        .extend(held.quarantined.iter().map(|q| format!("{month}: {q}")));
                    found.months.push((month.clone(), Arc::clone(held)));
                    if bars >= sessions {
                        break;
                    }
                }
                Err((true, _)) => found.pending.push(month.clone()),
                Err((false, why)) => found.unread.push(why.clone()),
            }
        }
        match tail_of(&found, market, name, sessions, now_ns) {
            Ok((rows, later)) => each(name, Ok(rows), later),
            Err(why) => each(name, Err(why), None),
        }
    }
    held.len()
}

/// The newest lake `M1` minute of `inst` on a trading day after `after_day` (`YYYY-MM-DD`, the
/// judged daily bar's — a minute of that day or before is not newer than its close) knowable at
/// `now_ns`: `(close, the minute's end)`. The `bars` dataset holds the regular session and a
/// committed minute is complete. `Ok(None)` = no such row; `Err` = a folder or partition could
/// not be read. The desk pattern scenario's last price (`desk_pattern.rs`, "Last price").
pub(crate) fn last_lake_minute(
    reads: &InstrumentReads,
    inst: &Instrument,
    after_day: &str,
    now_ns: i64,
) -> Result<Option<(Price, i64)>, String> {
    const MINUTE_NS: i64 = 60_000_000_000;
    let lake = lake_root(reads.root());
    let market = market_key(inst.market);
    let listing = match intraday_listing(&lake, BARS_DATASET, market, Tf::M1) {
        Ok(listing) => listing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("lake 분봉 폴더를 읽을 수 없음 — {error}")),
    };
    // Newest day first (`intraday_listing`); only days after the judged one.
    for (day, parts) in listing.iter().filter(|(day, _)| label_of(day) > after_day) {
        let mut newest: Option<Row> = None;
        for (partition, generation) in parts {
            let Some(month) = reads
                .intraday()
                .get_or_load(&lake, BARS_DATASET, partition, *generation, &inst.symbol)
                .map_err(|why| format!("{day} 분봉 파티션을 읽을 수 없음 — {why}"))?
            else {
                continue;
            };
            for row in month.of(&inst.symbol) {
                let newer = newest
                    .as_ref()
                    .is_none_or(|kept| (row.ts_ns, row.revision) > (kept.ts_ns, kept.revision));
                if row.available_ns <= now_ns && newer {
                    newest = Some(row);
                }
            }
        }
        if let Some(row) = newest {
            let close = Price::new(row.close, row.scale)
                .map_err(|error| format!("{day} 분봉 종가를 읽을 수 없음 — {error}"))?;
            return Ok(Some((close, row.ts_ns.saturating_add(MINUTE_NS))));
        }
    }
    Ok(None)
}

/// The as-of session of `symbol` in `market` at `now_ns`: the market-local trade date of its
/// newest daily bar knowable then (`pit_available_at_ns <= now_ns`) — the session the runner's
/// screen reads (`screen.as_of_bar_ns`) and judges the lake facts against. `Err` says why there
/// is none: a newer month not decoded yet or unreadable (as [`last_closes`] leaves a symbol out),
/// no knowable bar.
pub fn knowable_session(
    reads: &InstrumentReads,
    market: &str,
    symbol: &str,
    now_ns: i64,
) -> Result<chrono::NaiveDate, String> {
    let lake = lake_root(reads.root());
    let market = market_key(market);
    let listing = scan(&lake, market).map_err(|e| format!("일봉 lake 를 읽을 수 없음 — {e}"))?;
    let found = reads.index().find(&lake, market, symbol, &listing, 1);
    if let Some(month) = found.unread.first() {
        return Err(format!("일봉 월을 읽을 수 없음 — {month}"));
    }
    if let Some(month) = found.pending.first() {
        return Err(format!("일봉 {month} 을 아직 읽는 중 — 잠시 뒤 다시"));
    }
    let last = found
        .months
        .iter()
        .flat_map(|(_, month)| month.of(symbol).iter())
        .filter(|row| row.available_ns <= now_ns)
        .max_by_key(|row| row.ts_ns)
        .ok_or_else(|| format!("{symbol} 의 지금 알 수 있는 완료 일봉 없음"))?;
    local_date(market, last.ts_ns)
        .and_then(|day| chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").ok())
        .ok_or_else(|| format!("{symbol} 마지막 일봉의 거래일을 정할 수 없음"))
}

/// One served daily-grain bar: its label date, its row and its quality, and
/// for a roll-up the sessions it holds and its last trade date.
#[derive(Clone, Debug)]
struct DayBar {
    day: String,
    row: Row,
    quality: String,
    sessions: u32,
    last_day: String,
    /// The bar is (or a roll-up holds) the forming daily bar of a session whose daily bar is
    /// not committed yet ([`forming_daily`]) — served, never an overlay input.
    forming: bool,
}

/// The period a trade date belongs to: the ISO week (`W1`) or the month (`MN1`).
fn period_key(day: &str, tf: Tf) -> Option<String> {
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    match tf {
        Tf::W1 => {
            let week = chrono::Datelike::iso_week(&date);
            Some(format!("{}-W{:02}", week.year(), week.week()))
        }
        Tf::MN1 => Some(day.get(..7)?.to_string()),
        _ => Some(day.to_string()),
    }
}

/// A trade date's ISO week as one ordered number (`iso_year × 100 + week`) —
/// non-decreasing over chronological dates.
fn iso_week_key(day: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let week = chrono::Datelike::iso_week(&date);
    Some(i64::from(week.year()) * 100 + i64::from(week.week()))
}

fn period_is_completed(day: &str, tf: Tf, current_period: Option<&str>) -> bool {
    period_key(day, tf)
        .zip(current_period)
        .is_some_and(|(period, current)| period.as_str() < current)
}

/// `row` with its prices and turnover at `scale` (no fewer decimals than its own; exact, `None`
/// on overflow) — [`at_scale`] of one row.
fn row_at_scale(row: &Row, scale: u8) -> Option<Row> {
    at_scale(std::slice::from_ref(row), scale)?.pop()
}

/// Rolls completed daily bars (oldest first) up into weekly or monthly bars
/// ([`ROLLUP_RULE`]). The lake writes each bar at the fewest decimals its own
/// values need (a US day with a sub-cent print, or a forming bar whose minutes
/// do not fit the lane's scale, has more), so a period's bars are summed at
/// the largest scale among them — exactly, every value lifted; a bar whose
/// values would overflow there starts a new bar rather than rounding.
fn roll_up(days: Vec<DayBar>, tf: Tf) -> Vec<DayBar> {
    let mut out: Vec<DayBar> = Vec::new();
    let mut current: Option<String> = None;
    for mut bar in days {
        let key = period_key(&bar.day, tf);
        let same_period = key.is_some() && key == current;
        if let Some(acc) = out
            .last_mut()
            .filter(|acc| same_period && acc.row.scale != bar.row.scale)
        {
            let scale = acc.row.scale.max(bar.row.scale);
            if let (Some(lifted), Some(next)) =
                (row_at_scale(&acc.row, scale), row_at_scale(&bar.row, scale))
            {
                acc.row = lifted;
                bar.row = next;
            }
        }
        match out.last_mut() {
            Some(acc) if same_period && acc.row.scale == bar.row.scale => {
                acc.row.high = acc.row.high.max(bar.row.high);
                acc.row.low = acc.row.low.min(bar.row.low);
                acc.row.close = bar.row.close;
                acc.row.volume = acc.row.volume.saturating_add(bar.row.volume);
                acc.row.turnover_raw = acc
                    .row
                    .turnover()
                    .zip(bar.row.turnover())
                    .map_or(NO_TURNOVER, |(a, b)| a.saturating_add(b));
                acc.row.available_ns = acc.row.available_ns.max(bar.row.available_ns);
                acc.row.revision = acc.row.revision.max(bar.row.revision);
                if acc.quality == "HEALTHY" && bar.quality != "HEALTHY" {
                    acc.quality = bar.quality;
                }
                acc.sessions += 1;
                acc.last_day = bar.day;
                acc.forming |= bar.forming;
            }
            _ => {
                current = key;
                out.push(bar);
            }
        }
    }
    out
}

/// One lane's completed daily bars as the month index holds them — what a
/// daily-grain answer serves and what an intraday answer's price basis is
/// read from ([`assemble_daily`]).
struct DailyLane {
    /// The months read, newest first.
    months: Vec<(String, Arc<Month>)>,
    /// Months not decoded yet (the background warmer is started).
    pending: Vec<String>,
    /// Months and bars that could not be read.
    unread: Vec<String>,
    schemas: Vec<String>,
    id_schemes: Vec<String>,
    /// Every assembled daily bar, oldest first: the highest revision of each day.
    all: Vec<DayBar>,
    /// Each bar's row `source_id` (the price basis).
    bar_sources: Vec<String>,
}

/// Every daily bar of `symbol` in the months of `listing` the index holds
/// ([`D1Index::find`]) — the whole stored lane, the one every daily-grain
/// page and every intraday answer's price basis is read from.
fn assemble_daily(
    reads: &InstrumentReads,
    lake: &Path,
    market: &'static str,
    symbol: &str,
    listing: &[(String, Option<u64>)],
) -> DailyLane {
    let found = reads
        .index()
        .find(lake, market, symbol, listing, usize::MAX);
    if !found.pending.is_empty() {
        reads.index().spawn_warm(lake.to_path_buf(), market);
    }
    assemble(found, market, symbol)
}

/// The newest [`VERDICT_MONTHS`] of `symbol`'s daily lane, every one of them read now
/// ([`D1Index::find_window`]) — the window a last-bar setup verdict judges (`setups::last_bar_scan`),
/// never the part a cold index happened to hold. `pending` = months that could not be read even
/// so; the verdict states it instead of judging a short lane.
fn assemble_window(
    reads: &InstrumentReads,
    lake: &Path,
    market: &'static str,
    symbol: &str,
    listing: &[(String, Option<u64>)],
) -> DailyLane {
    let found = reads
        .index()
        .find_window(lake, market, listing, VERDICT_MONTHS);
    assemble(found, market, symbol)
}

/// The months of `found` as one lane of `symbol` ([`assemble_daily`], [`assemble_window`]).
fn assemble(found: Found, market: &'static str, symbol: &str) -> DailyLane {
    // Assemble: the highest revision of each day, oldest first.
    let mut by_ts: BTreeMap<i64, (Row, &Month)> = BTreeMap::new();
    let mut schemas: Vec<String> = Vec::new();
    let mut id_schemes: Vec<String> = Vec::new();
    for (_, month) in &found.months {
        if !schemas.contains(&month.schema) {
            schemas.push(month.schema.clone());
        }
        for scheme in &month.id_schemes {
            if !id_schemes.contains(scheme) {
                id_schemes.push(scheme.clone());
            }
        }
        for row in month.of(symbol) {
            match by_ts.get(&row.ts_ns) {
                Some((kept, _)) if kept.revision >= row.revision => {}
                _ => {
                    by_ts.insert(row.ts_ns, (row, month));
                }
            }
        }
    }
    let days_seen = by_ts.len();
    let mut unread = found.unread;
    // Every assembled daily bar (the overlays' warm-up), then the served tail,
    // each with its row's `source_id` (the price basis).
    let mut all: Vec<DayBar> = Vec::with_capacity(days_seen);
    let mut bar_sources: Vec<String> = Vec::with_capacity(days_seen);
    for (row, month) in by_ts.into_values() {
        match local_date(market, row.ts_ns) {
            Some(day) => {
                bar_sources.push(
                    month
                        .sources
                        .get(usize::from(row.source))
                        .filter(|_| row.source != NO_SOURCE)
                        .cloned()
                        .unwrap_or_default(),
                );
                all.push(DayBar {
                    last_day: day.clone(),
                    day,
                    row,
                    quality: month
                        .qualities
                        .get(usize::from(row.quality))
                        .cloned()
                        .unwrap_or_default(),
                    sessions: 1,
                    forming: false,
                });
            }
            None => unread.push(format!("거래일을 정할 수 없는 봉 {}", row.ts_ns)),
        }
    }
    DailyLane {
        months: found.months,
        pending: found.pending,
        unread,
        schemas,
        id_schemes,
        all,
        bar_sources,
    }
}

/// The first bar of `lane` (a page's bars and every bar before them) the
/// single-set overlays read (module notes, "Paging"): the window a daily
/// request has always read — its months, newest first, until they held
/// [`MAX_BARS`] daily bars, i.e. from the first bar of the month the
/// [`MAX_BARS`]-th bar back from the page's last falls in — never past the
/// page's first bar (`from`); the whole lane for a weekly / monthly roll-up
/// (it always read every month).
fn single_set_from(lane: &[DayBar], from: usize, rolled: bool) -> usize {
    if rolled || lane.len() <= MAX_BARS {
        return 0;
    }
    let month = lane[lane.len() - MAX_BARS].day.get(..7);
    lane.partition_point(|bar| bar.day.get(..7) < month)
        .min(from)
}

/// The Unix second the market-local trading day `day` (`YYYY-MM-DD`, or a
/// month `YYYY-MM` — its first day) starts at.
fn day_start_s(market: MarketId, day: &str) -> Option<i64> {
    use chrono::TimeZone;
    let text = if day.len() == 7 {
        format!("{day}-01")
    } else {
        day.to_string()
    };
    let date = chrono::NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok()?;
    market_tz(market)
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|at| at.timestamp())
}

// ── the forming daily bar (module notes, "The forming daily bar") ──────────

/// `forming_daily.rule` of a daily-grain answer.
pub const FORMING_RULE: &str = "진행 중 일봉 — 마지막 완료 일봉 뒤 가장 새 거래일의 정규장 분봉(lake 분봉 bars → 수집기 REST 테이프 bars_rest → \
수집기 캐시의 정규장 분, 같은 분은 앞의 것)을 묶음: 시가 = 첫 분 시가, 고가 = 최고, 저가 = 최저, 종가 = 마지막 분 종가, \
거래량·거래대금 = 합(거래대금 없는 분이 있으면 없음 · 정규장 분봉의 합이라 완료 일봉의 거래량 기준과 다를 수 있음), 품질 = 첫 비정상 분 품질, \
봉 날짜 = 그 거래일(정규장 시작 시각). 그날 일봉이 커밋되면 커밋 봉만. 일봉 색인 준비 중 · 분봉 파티션을 못 읽음 · 가격 기준 미확인(UNREADABLE) · \
일봉 뷰 뒤 기업행위 효력일이 그날까지 옴(EX_DATE_AFTER_DAILY_VIEW)이면 붙이지 않고 reason 에 적음. 겹침·통계에 넣지 않음(forming_last)";

/// Minute days after the last committed daily bar the forming bar is looked for on, newest
/// first — a lane whose daily writer stopped is not read back through every minute day.
const FORMING_LOOKBACK_DAYS: usize = 3;

/// `forming_daily.reason`: an older page (the forming bar is the newest bar).
const FORMING_OLDER_PAGE: &str = "OLDER_PAGE";
/// `forming_daily.reason`: daily months still being decoded (the lane's last bar is not known).
const FORMING_INDEX_WARMING: &str = "INDEX_WARMING";
/// `forming_daily.reason`: no regular-session minute of the instrument after the last
/// committed daily bar.
const FORMING_NO_MINUTES: &str = "NO_MINUTES";
/// `forming_daily.reason`: a minute folder or partition of the day could not be read.
const FORMING_MINUTES_UNREADABLE: &str = "MINUTES_UNREADABLE";
/// `forming_daily.reason`: the minutes could not be summed into one bar, or the day's label
/// could not be made.
const FORMING_AGGREGATE_FAILED: &str = "AGGREGATE_FAILED";
/// `forming_daily.reason`: the wall clock could not be read (no "today").
const FORMING_NO_CLOCK: &str = "NO_CLOCK";

/// The forming daily bar of a daily-grain answer ([`forming_daily`]), or why there is none.
struct Forming {
    /// The bar, `None` = not appended.
    bar: Option<DayBar>,
    /// Its `row_sources[]` code — the minutes' sources by the five-minute rule (`LIVE` when a
    /// cache minute is in it, else `LAKE_REST` when a tape minute is, else `LAKE`).
    source: &'static str,
    /// `forming_daily` of the answer.
    value: Value,
    /// The minute sources read (none when no minute day was looked at).
    files: Vec<SourceFile>,
}

impl Forming {
    /// No bar: `code` and its closed-code reason `why`, the trade date the bar would have, the
    /// last committed one and the files read.
    fn none(
        code: &'static str,
        why: Value,
        day: Option<&str>,
        last: Option<&str>,
        files: Vec<SourceFile>,
    ) -> Forming {
        let text = why["text"].as_str().unwrap_or_default().to_string();
        let mut value = json!({
            "rule": FORMING_RULE,
            "state": "NOT_APPENDED",
            "reason": code,
            "text": text,
            "trade_date": day,
            "last_committed_trade_date": last,
            "minutes": null,
            "first_minute": null,
            "last_minute": null,
            "opens_at_regular_open": null,
            "minute_sources": null,
            "skipped_days": [],
            "cut": null,
            // The one cause of every blank cell (SB-52 row reason), the two of their own below.
            "blank_reason": why,
        });
        forming_own_reasons(&mut value);
        Forming {
            bar: None,
            source: "LAKE",
            value,
            files,
        }
    }
}

/// The reasons of the `forming_daily` cells blank for a cause of their own: no committed bar
/// (`last_committed_trade_date`), no basis cut (`cut`).
fn forming_own_reasons(value: &mut Value) {
    if value["last_committed_trade_date"].is_null() {
        value["last_committed_trade_date_blank_reason"] =
            blank::not_applicable("이 종목의 완료 일봉 없음 — 진행 중 일봉만");
    }
    if value["cut"].is_null() {
        value["cut_blank_reason"] = blank::not_applicable("가격 기준 단절로 뺀 것이 아님");
    }
}

/// The start of the regular session of `day` (`YYYY-MM-DD`, market-local) as Unix ns — the
/// label a daily bar of that session carries (KR 09:00, US 09:30).
fn regular_open_ns(market: MarketId, day: &str) -> Option<i64> {
    use chrono::TimeZone;
    let open = match market {
        MarketId::Kr => stock_data::calendar::session::KR_CONTINUOUS_OPEN,
        MarketId::Us => stock_data::calendar::session::US_REGULAR_OPEN,
    }
    .minutes_since_midnight();
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    market_tz(market)
        .from_local_datetime(&date.and_hms_opt(u32::from(open / 60), u32::from(open % 60), 0)?)
        .earliest()
        .and_then(|at| at.timestamp_nanos_opt())
}

/// `raw` at `from` decimals put at `to` decimals — exactly, or `None` (it does not fit, or a
/// lower scale would round).
fn rescale(raw: i64, from: u8, to: u8) -> Option<i64> {
    if to >= from {
        10i64
            .checked_pow(u32::from(to - from))
            .and_then(|m| raw.checked_mul(m))
    } else {
        let d = 10i64.checked_pow(u32::from(from - to))?;
        if raw % d == 0 { Some(raw / d) } else { None }
    }
}

/// The regular-session minutes of one day (time order) as one daily bar ([`FORMING_RULE`]): at
/// the minutes' largest scale, then at `lane_scale` (the lane's last bar's) when every value
/// fits it exactly — a weekly or monthly roll-up then holds it with that week's bars.
fn sum_minutes(minutes: &[&Minute], ts_ns: i64, lane_scale: Option<u8>) -> Result<Row, String> {
    let first = minutes.first().ok_or("분봉 없음")?;
    let last = minutes.last().ok_or("분봉 없음")?;
    let scale = minutes.iter().map(|m| m.row.scale).max().unwrap_or(0);
    let lift = |raw: i64, from: u8| {
        rescale(raw, from, scale)
            .ok_or_else(|| format!("값 {raw} 을 소수 {scale}자리로 옮길 수 없음"))
    };
    let mut high = i64::MIN;
    let mut low = i64::MAX;
    let mut volume: i64 = 0;
    let mut turnover: Option<i64> = Some(0);
    for m in minutes {
        let r = &m.row;
        high = high.max(lift(r.high, r.scale)?);
        low = low.min(lift(r.low, r.scale)?);
        volume = volume
            .checked_add(r.volume)
            .ok_or("거래량 합이 범위를 넘음")?;
        turnover = match (turnover, r.turnover()) {
            (Some(sum), Some(t)) => Some(
                sum.checked_add(lift(t, r.scale)?)
                    .ok_or("거래대금 합이 범위를 넘음")?,
            ),
            _ => None,
        };
    }
    let mut row = Row {
        ts_ns,
        open: lift(first.row.open, first.row.scale)?,
        high,
        low,
        close: lift(last.row.close, last.row.scale)?,
        volume,
        turnover_raw: turnover.unwrap_or(NO_TURNOVER),
        available_ns: minutes
            .iter()
            .map(|m| m.row.available_ns)
            .max()
            .unwrap_or(0),
        revision: 0,
        scale,
        quality: 0,
        source: NO_SOURCE,
    };
    if let Some(to) = lane_scale.filter(|to| *to != scale) {
        let at = |raw: i64| rescale(raw, scale, to);
        let moved = (
            at(row.open),
            at(row.high),
            at(row.low),
            at(row.close),
            turnover.map_or(Some(NO_TURNOVER), at),
        );
        if let (Some(open), Some(high), Some(low), Some(close), Some(turnover_raw)) = moved {
            row = Row {
                open,
                high,
                low,
                close,
                turnover_raw,
                scale: to,
                ..row
            };
        }
    }
    Ok(row)
}

/// The forming daily bar of `inst` (module notes, "The forming daily bar"): the newest of the
/// [`FORMING_LOOKBACK_DAYS`] minute days after `lane`'s last committed bar, through `today`
/// (market-local), that holds regular-session minutes of it — read as the intraday answer reads
/// them: the lake's `bars` ([`add_lake_minutes`]), then the REST tape's `bars_rest`
/// ([`read_extended`]), then the live cache's regular minutes (`cached`, [`live_minute`]); a
/// minute already held stays. Appended only when the day's minutes are on `basis` (the view the
/// answer built — [`intraday_basis::forming_session`]) and every partition of the day was read.
fn forming_daily(
    reads: &InstrumentReads,
    lake: &Path,
    inst: &Instrument,
    lane: &[DayBar],
    basis: &ChartBasis,
    cached: &[stock_stream::live::store::StoredBar],
    today: &str,
) -> Forming {
    let market = market_key(inst.market);
    let market_id = market_id(market);
    let last = lane.last().map(|bar| bar.day.clone());
    let last = last.as_deref();
    let after = |day: &str| last.is_none_or(|l| day > l) && day <= today;
    // The minute days after the last committed bar, from each dataset's day folders (names only)
    // and the cache's regular minutes.
    let dir = |dataset: &str| lake.join(format!("{dataset}/market={market}/tf=M1"));
    // A folder that cannot be listed is unread (`date=` names no day: it touches every day).
    let listed =
        |dataset: &str, unread: &mut Vec<String>| match intraday_days(&dir(dataset), &|name| {
            after(label_of(name))
        }) {
            Ok(days) => days,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                unread.push(format!("{dataset} 분봉 폴더를 읽을 수 없음 — {error}"));
                Vec::new()
            }
        };
    let mut bars_unread: Vec<String> = Vec::new();
    let mut rest_unread: Vec<String> = Vec::new();
    let bars_days = listed(BARS_DATASET, &mut bars_unread);
    let rest_days = listed(BARS_REST_DATASET, &mut rest_unread);
    let live: Vec<&stock_stream::live::fetch::LiveBar> = cached
        .iter()
        .map(|stored| &stored.bar)
        .filter(|bar| bar.session == DisplaySession::Regular && after(&bar.trade_date))
        .collect();
    let mut days: Vec<String> = bars_days
        .iter()
        .chain(&rest_days)
        .map(|name| label_of(name).to_string())
        .chain(live.iter().map(|bar| bar.trade_date.clone()))
        .collect();
    days.sort_unstable_by(|a, b| b.cmp(a));
    days.dedup();
    days.truncate(FORMING_LOOKBACK_DAYS);
    let (Some(newest), Some(oldest)) = (days.first().cloned(), days.last().cloned()) else {
        if !bars_unread.is_empty() || !rest_unread.is_empty() {
            return Forming::none(
                FORMING_MINUTES_UNREADABLE,
                blank::error(
                    "분봉 폴더를 읽지 못해 진행 중 일봉을 만들 수 없음",
                    "lake bars·bars_rest M1",
                    &[bars_unread, rest_unread].concat().join("; "),
                    None,
                ),
                None,
                last,
                Vec::new(),
            );
        }
        return Forming::none(
            FORMING_NO_MINUTES,
            blank::not_ready(
                match last {
                    Some(last) => format!(
                        "마지막 완료 일봉({last}) 뒤 이 종목 정규장 분봉 없음 — 장 시작 전이거나 수집기가 아직 받지 않음"
                    ),
                    None => "이 종목 정규장 분봉 없음 — 장 시작 전이거나 수집기가 아직 받지 않음"
                        .to_string(),
                },
                None,
                None,
                "",
            ),
            None,
            last,
            Vec::new(),
        );
    };
    // The lake's regular minutes of those days, every partition on up to `INTRADAY_READERS`
    // threads (as `read_extended` reads its own), merged in listing order.
    let mut by_ts: BTreeMap<i64, Minute> = BTreeMap::new();
    let mut schemas: Vec<String> = Vec::new();
    let jobs: Vec<(String, String, u64)> = bars_days
        .iter()
        .filter(|name| days.iter().any(|day| day == label_of(name)))
        .flat_map(|name| {
            day_partitions(&dir(BARS_DATASET), market, Tf::M1, name)
                .into_iter()
                .map(move |(partition, generation)| (name.clone(), partition, generation))
        })
        .collect();
    let loaded = load_parallel(&jobs, |(_, partition, generation)| {
        reads
            .intraday()
            .get_or_load(lake, BARS_DATASET, partition, *generation, &inst.symbol)
    });
    for ((name, _, _), result) in jobs.iter().zip(loaded) {
        match result {
            Ok(Some(month)) => {
                bars_unread.extend(month.quarantined.iter().map(|q| format!("{name}: {q}")));
                add_lake_minutes(&month, &inst.symbol, market_id, &|_| true, &mut by_ts);
            }
            Ok(None) => {}
            Err(why) => bars_unread.push(format!("{name}: {why}")),
        }
    }
    let bars_file = SourceFile {
        name: "lake_bars_m1",
        path: format!("{LAKE_ROOT}/{}", prefix(market, Tf::M1.code())),
        mtime: None,
        status: if !bars_unread.is_empty() {
            SourceStatus::Unreadable
        } else if bars_days.is_empty() {
            SourceStatus::Missing
        } else {
            SourceStatus::Ok
        },
        blank_reason: if !bars_unread.is_empty() {
            Some(format!(
                "읽지 못한 분봉 폴더·파티션·파일 {}건",
                bars_unread.len()
            ))
        } else {
            bars_days
                .is_empty()
                .then(|| "마지막 완료 일봉 뒤 lake 정규장 분봉 날 없음".to_string())
        },
    };
    // The REST tape's regular minutes of the same days; a minute the lake holds stays.
    let datasets: &[&'static str] = &[BARS_REST_DATASET];
    let rest = read_extended(
        reads,
        lake,
        inst,
        (datasets, market, Tf::M1),
        (Some(oldest.as_str()), Some(newest.as_str()), None),
        &mut by_ts,
        &mut schemas,
    );
    // The live cache's regular minutes of those days; a minute the lake holds stays.
    for bar in &live {
        if days.contains(&bar.trade_date) && !by_ts.contains_key(&bar.ts_ns) {
            by_ts.insert(bar.ts_ns, live_minute(bar, market_id));
        }
    }
    let unread: Vec<String> = bars_unread
        .into_iter()
        .chain(rest_unread)
        .chain(rest.iter().flat_map(|read| read.unread.iter().cloned()))
        .collect();
    let mut files = vec![bars_file];
    files.extend(rest.into_iter().map(|read| read.file));
    // The newest day holding a minute; the older ones are left (stated).
    let held = |day: &str| by_ts.values().any(|m| m.trade_date == day);
    let Some(day) = days.iter().find(|day| held(day)).cloned() else {
        return Forming::none(
            FORMING_NO_MINUTES,
            blank::not_ready(
                format!(
                    "{} 의 분봉 파티션에 이 종목 정규장 분봉 없음 — 수집기가 아직 받지 않음",
                    days.join(", ")
                ),
                None,
                None,
                "",
            ),
            None,
            last,
            files,
        );
    };
    let skipped: Vec<&String> = days.iter().filter(|d| **d < day && held(d)).collect();
    let on_day: Vec<String> = unread
        .iter()
        .filter(|entry| entry.contains(&format!("date={day}")) || !entry.contains("date="))
        .cloned()
        .collect();
    if !on_day.is_empty() {
        return Forming::none(
            FORMING_MINUTES_UNREADABLE,
            blank::error(
                format!(
                    "{day} 분봉 파티션·파일을 읽지 못함 — 진행 중 일봉에 빠진 분이 있을 수 있어 붙이지 않음"
                ),
                "lake bars·bars_rest M1",
                &on_day.join("; "),
                None,
            ),
            Some(day.as_str()),
            last,
            files,
        );
    }
    let minutes: Vec<&Minute> = by_ts.values().filter(|m| m.trade_date == day).collect();
    let tz = market_tz(market_id);
    let at = |m: &&Minute| local_datetime(m.row.ts_ns, tz).format("%H:%M").to_string();
    let count = |source: Source| minutes.iter().filter(|m| m.source == source).count();
    let source = [Source::Live, Source::LakeRest, Source::Lake]
        .into_iter()
        .find(|source| count(*source) > 0)
        .unwrap_or(Source::Lake);
    let open_ns = regular_open_ns(market_id, &day);
    let minute_sources: Vec<Value> = [Source::Lake, Source::LakeRest, Source::Live]
        .into_iter()
        .filter(|source| count(*source) > 0)
        .map(|source| json!({"source": source.code(), "minutes": count(source)}))
        .collect();
    let mut value = json!({
        "rule": FORMING_RULE,
        "state": "APPENDED",
        "reason": null,
        "text": "",
        "trade_date": day,
        "last_committed_trade_date": last,
        "minutes": minutes.len(),
        "first_minute": minutes.first().map(at),
        "last_minute": minutes.last().map(at),
        "opens_at_regular_open": open_ns.zip(minutes.first()).map(|(open, m)| m.row.ts_ns == open),
        "minute_sources": minute_sources,
        "skipped_days": skipped,
        "cut": null,
    });
    let not_appended = |value: &mut Value, code: &'static str, why: &Value| {
        value["state"] = json!("NOT_APPENDED");
        value["reason"] = json!(code);
        value["text"] = why["text"].clone();
    };
    let session = stock_analysis::time::parse_date(&day).ok();
    let summed = open_ns
        .ok_or_else(|| format!("{day} 정규장 시작 시각을 정할 수 없음"))
        .and_then(|open| sum_minutes(&minutes, open, lane.last().map(|bar| bar.row.scale)));
    let outcome: Result<Row, (&'static str, Value)> = match (session, summed) {
        (None, _) => Err((
            FORMING_AGGREGATE_FAILED,
            blank::unjudgeable(
                format!("거래일 {day} 을 날짜로 읽지 못함"),
                "분봉 거래일",
                "형식",
            ),
        )),
        (_, Err(why)) => Err((
            FORMING_AGGREGATE_FAILED,
            blank::error(
                format!("{day} 분봉을 일봉으로 묶지 못함 — {why}"),
                "chart forming_daily",
                &why,
                None,
            ),
        )),
        (Some(session), Ok(row)) => match intraday_basis::forming_session(basis, session) {
            Ok(()) => Ok(row),
            Err((code, why)) => {
                if code == intraday_basis::EX_DATE_AFTER_DAILY_VIEW {
                    value["cut"] = why.clone();
                }
                Err((code, why))
            }
        },
    };
    match outcome {
        Ok(row) => {
            value["text"] = json!(format!(
                "진행 중 일봉 {day} — 정규장 분봉 {}개({}–{})를 묶음 · 그날 일봉 커밋 전",
                minutes.len(),
                value["first_minute"].as_str().unwrap_or_default(),
                value["last_minute"].as_str().unwrap_or_default(),
            ));
            let quality = minutes
                .iter()
                .map(|m| m.quality.as_str())
                .find(|q| *q != "HEALTHY")
                .unwrap_or("HEALTHY")
                .to_string();
            blank::reason_nulls(&mut value, |key: &str| match key {
                "reason" => blank::not_applicable("붙임 — 붙이지 않은 사유 없음"),
                "last_committed_trade_date" => {
                    blank::not_applicable("이 종목의 완료 일봉 없음 — 진행 중 일봉만")
                }
                "cut" => {
                    blank::not_applicable("가격 기준 단절 없음 — 그날 분봉은 일봉 뷰의 기준(원가)")
                }
                _ => unstated("forming_daily", key),
            });
            Forming {
                bar: Some(DayBar {
                    day: day.clone(),
                    row,
                    quality,
                    sessions: 1,
                    last_day: day,
                    forming: true,
                }),
                source: source.code(),
                value,
                files,
            }
        }
        Err((code, why)) => {
            not_appended(&mut value, code, &why);
            // A cut's entry is `cuts[]`-shaped, not a closed-code reason: the cells it leaves
            // blank say it in one.
            let blank_why = if code == intraday_basis::EX_DATE_AFTER_DAILY_VIEW {
                blank::unjudgeable(
                    why["text"].as_str().unwrap_or_default(),
                    "price_basis",
                    "일봉 뷰 뒤 기업행위 효력일 — 그날 원가는 다른 기준",
                )
            } else {
                why.clone()
            };
            // The one cause of every blank cell (SB-52 row reason), the two of their own beside.
            value["blank_reason"] = blank_why;
            forming_own_reasons(&mut value);
            Forming {
                bar: None,
                source: "LAKE",
                value,
                files,
            }
        }
    }
}

/// `D1` (completed daily bars) or their `W1`/`MN1` roll-up: the `limit` bars
/// that start before `before` (Unix seconds; `None` = the newest), sliced from
/// the one view of the whole stored lane (module notes, "Paging").
fn read_daily(
    reads: &InstrumentReads,
    inst: &Instrument,
    tf: Tf,
    limit: usize,
    with_overlays: bool,
    before: Option<i64>,
    avwap_anchor: Option<i64>,
) -> Answer {
    let rolled = matches!(tf, Tf::W1 | Tf::MN1);
    let basis = if rolled {
        "DAILY_BARS_ROLLED_UP"
    } else {
        "COMPLETED_DAILY_BAR"
    };
    let as_of_blank = match tf {
        Tf::W1 => "주봉 — 거래일만(시각 없음) · 완료 일봉을 묶음",
        Tf::MN1 => "월봉 — 거래일만(시각 없음) · 완료 일봉을 묶음",
        _ => "일봉 — 거래일만(시각 없음)",
    };
    // Each reader's share of a slow daily chart (`blocking::Parts`).
    let mut parts = crate::surface_http::blocking::Parts::new(
        "chart.read_daily",
        format!("{}:{}", inst.market, inst.symbol),
    );
    parts.note("tf", json!(tf.code()));
    parts.note("limit", json!(limit));
    parts.note("overlays", json!(with_overlays));
    parts.note("before", json!(before));
    let lake = lake_root(reads.root());
    let market = market_key(inst.market);
    let path = format!("{LAKE_ROOT}/{}", prefix(market, "D1"));
    // "Today" (market-local) — the forming daily bar's last day and the current period of a
    // weekly / monthly roll-up; an unknown clock is no today.
    let today = setups::wall_ns().and_then(|ns| local_date(market, ns));
    let (cached, cache_file) = reads.live_minutes(market_id(market), &inst.symbol);
    parts.mark("live_minutes");
    let timeframes = timeframes(&lake, market, !cached.is_empty());
    parts.mark("timeframes");
    let scanned = scan(&lake, market);
    parts.mark("scan");
    let listing = match scanned {
        Ok(listing) => listing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let reason = "lake 에 이 시장 일봉 파티션 없음".to_string();
            let mut data = json!({
                "market": inst.market, "symbol": inst.symbol, "tf": tf.code(),
                "basis": basis,
                "columns": COLUMNS, "rows": null, "rows_blank_reason": reason,
                "completeness": "COMPLETE", "pending_months": [], "completeness_blank_reason": null,
                "bar_count": 0, "total_count": null, "last_trade_date": null,
                "as_of": null, "as_of_blank_reason": as_of_blank,
                "received_at": null,
                "months_read": [], "unread": [], "schema_versions": [], "id_schemes": [],
                "timeframes": timeframes,
                "price_basis": null, "factor_revision": null, "applied_actions": [],
                "cuts": null, "cuts_blank_reason": "봉 없음", "break_marks": null,
                "row_ts": [], "before": before, "has_older": false, "older_cursor": null,
                "row_sources": [], "forming_last": false, "forming_daily": null,
            });
            if rolled {
                data["rollup_rule"] = json!(ROLLUP_RULE);
                data["bar_sessions"] = json!([]);
                data["bar_last_trade_date"] = json!([]);
            }
            if with_overlays {
                data["overlays"] = Value::Null;
            }
            // Every value this answer leaves blank has the one cause: no daily partition yet.
            let none_yet = blank::not_ready(format!("{reason} — 일봉 적재 전"), None, None, "");
            blank::reason_nulls(&mut data, |key: &str| match key {
                "before" => {
                    blank::not_applicable("첫 쪽 — 요청에 before 커서 없음(가장 새 봉부터)")
                }
                "total_count" | "last_trade_date" | "received_at" | "price_basis"
                | "factor_revision" | "break_marks" | "older_cursor" | "overlays"
                | "forming_daily" => none_yet.clone(),
                _ => unstated("ui.instrument_chart.v1", key),
            });
            return Ok((
                data,
                vec![SourceFile {
                    name: "lake_bars_d1",
                    path,
                    mtime: None,
                    status: SourceStatus::Missing,
                    blank_reason: Some(reason),
                }],
            ));
        }
        Err(error) => {
            return Err(Refused::Unavailable(format!(
                "lake 일봉 폴더를 읽을 수 없음 — {error}"
            )));
        }
    };
    let DailyLane {
        months,
        pending,
        unread,
        schemas,
        id_schemes,
        mut all,
        bar_sources,
    } = assemble_daily(reads, &lake, market, &inst.symbol, &listing);
    parts.mark("assemble_daily");
    parts.note("bars", json!(all.len()));
    parts.note("pending_months", json!(pending.len()));
    // DAT-13: the served daily bars are the lane's view (module doc "Price
    // basis") — built once over the whole stored lane, before the weekly /
    // monthly roll-up, so every page is a slice of the one view (anchored on
    // the lane's last bar) and never re-based on a page of its own.
    // `minutes`: the raw multipliers too — the CVD pane puts the stored session deltas (the
    // prints' volumes) on the view by the minutes' rule (`cvd`).
    let (price_basis, edge_basis) = chart_basis(
        &lake,
        market,
        &inst.symbol,
        &mut all,
        &bar_sources,
        &months,
        with_overlays,
    );
    parts.mark("chart_basis");
    // The CVD pane's sessions (`cvd::daily_sessions`), read on the daily lane before any roll-up.
    let cvd_sessions = with_overlays.then(|| {
        let days: Vec<String> = all.iter().map(|bar| bar.day.clone()).collect();
        let sessions = cvd::daily_sessions(
            &lake,
            reads.deltas(),
            market_id(market),
            &inst.symbol,
            &days,
            &price_basis,
            setups::wall_ns().unwrap_or(i64::MAX),
        );
        (days, sessions)
    });
    parts.mark("cvd_sessions");
    // The forming daily bar (module notes, "The forming daily bar"): after the committed lane,
    // on the first page only, never before the view is built nor through it.
    let mut forming = if before.is_some() {
        Forming::none(
            FORMING_OLDER_PAGE,
            blank::not_applicable("지난 쪽 — 진행 중 일봉은 가장 새 봉까지 받는 첫 쪽에만"),
            None,
            all.last().map(|bar| bar.day.as_str()),
            Vec::new(),
        )
    } else if !pending.is_empty() {
        Forming::none(
            FORMING_INDEX_WARMING,
            blank::not_ready(
                format!(
                    "일봉 색인 준비 중 — {}개월 검증·해독 전이라 마지막 완료 일봉 날짜가 아직 정해지지 않음(곧 다시 요청)",
                    pending.len()
                ),
                u64::try_from(months.len()).ok(),
                u64::try_from(months.len() + pending.len()).ok(),
                "개월",
            ),
            None,
            all.last().map(|bar| bar.day.as_str()),
            Vec::new(),
        )
    } else if let Some(today) = today.as_deref() {
        forming_daily(reads, &lake, inst, &all, &price_basis, &cached, today)
    } else {
        Forming::none(
            FORMING_NO_CLOCK,
            blank::unjudgeable("시계를 읽지 못해 오늘을 정할 수 없음", "wall clock", "없음"),
            None,
            all.last().map(|bar| bar.day.as_str()),
            Vec::new(),
        )
    };
    parts.mark("forming_daily");
    if !forming.files.is_empty() {
        // Minutes were read for it: the live cache was one of their sources.
        forming.files.push(cache_file);
    }
    if let Some(bar) = forming.bar.take() {
        all.push(bar);
    }
    if rolled {
        all = roll_up(all, tf);
        parts.mark("roll_up");
    }
    // The first served-grain bar on the view's basis (after its last cut);
    // the drawn overlays start there.
    let basis_from = price_basis.overlay_from().map_or(0, |cut| {
        all.iter()
            .position(|bar| bar.day.as_str() >= cut.as_str())
            .unwrap_or(all.len())
    });
    // The current local period is displayed but not treated as a completed
    // weekly/monthly input. This is conservative at the last session close;
    // proving that close requires the pinned exchange calendar (not owned by
    // this independent chart reader). Unknown clock/period is not completed.
    // The forming daily bar — and a period that holds it — is never completed.
    let current_period = today
        .as_deref()
        .filter(|_| rolled)
        .and_then(|day| period_key(day, tf));
    let complete: Vec<bool> = all
        .iter()
        .map(|bar| {
            !bar.forming
                && (!rolled || period_is_completed(&bar.day, tf, current_period.as_deref()))
        })
        .collect();
    let total_seen = all.len();
    // The page: the `limit` bars that start before `before` (a bar's start =
    // its first session's label), the newest ones without it.
    let end = before.map_or(all.len(), |before| {
        all.partition_point(|bar| bar.row.ts_ns.div_euclid(1_000_000_000) < before)
    });
    let from = end.saturating_sub(limit);
    let days = &all[from..end];
    // Older bars exist when the lane holds bars before the page — or months
    // older than its first bar are still being decoded (the page then says
    // `PARTIAL`; the next page reads them once they are warm).
    let older_pending = days.first().is_some_and(|first| {
        pending.iter().any(|month| {
            month
                .strip_prefix("period=")
                .is_some_and(|m| first.day.get(..7).is_some_and(|f| m < f))
        })
    });
    let older_cursor = (from > 0 || older_pending)
        .then(|| {
            days.first()
                .map(|bar| bar.row.ts_ns.div_euclid(1_000_000_000))
        })
        .flatten();
    // The sessions the page's bars hold (a weekly / monthly bar: its first to
    // its last session) — its cuts, marks and applied factors are read there.
    let page_sessions = days.first().zip(days.last()).and_then(|(first, last)| {
        let first = stock_analysis::time::parse_date(&first.day).ok()?;
        let last = stock_analysis::time::parse_date(&last.last_day).ok()?;
        Some((first, last))
    });
    let rows: Vec<Value> = days
        .iter()
        .map(|bar| {
            let r = &bar.row;
            let scale = i64::from(r.scale);
            json!([
                bar.day,
                decimal(r.open, scale),
                decimal(r.high, scale),
                decimal(r.low, scale),
                decimal(r.close, scale),
                r.volume,
                r.turnover().map(|t| decimal(t, scale)),
                bar.quality
            ])
        })
        .collect();
    let (completeness, completeness_reason) = if pending.is_empty() {
        ("COMPLETE", None)
    } else if rows.is_empty() {
        (
            "NOT_READY",
            Some(format!(
                "일봉 색인 준비 중 — {}개월 검증·해독 전(곧 다시 요청)",
                pending.len()
            )),
        )
    } else {
        (
            "PARTIAL",
            Some(format!(
                "일봉 색인 준비 중 — {}개월 검증·해독 전이라 그 달의 봉이 빠져 있음(곧 다시 요청)",
                pending.len()
            )),
        )
    };
    let rows_blank = if !rows.is_empty() {
        None
    } else if let Some(reason) = &completeness_reason {
        Some(reason.clone())
    } else if months.is_empty() && unread.is_empty() {
        Some("lake 에 커밋된 일봉 달이 없음".to_string())
    } else if before.is_some() && end < all.len() {
        Some("이 커서보다 앞선 봉 없음 — 저장된 가장 오래된 봉까지 받음".to_string())
    } else {
        Some("일봉 적재 전".to_string())
    };
    let received = days.iter().map(|bar| bar.row.available_ns).max();
    // Why the page holds no bar (`rows_blank_reason`'s cause, coded): the reason of every
    // cell an empty page leaves blank.
    let empty_page = if !pending.is_empty() {
        blank::not_ready(
            format!(
                "일봉 색인 준비 중 — {}개월 검증·해독 전(곧 다시 요청)",
                pending.len()
            ),
            u64::try_from(months.len()).ok(),
            u64::try_from(months.len() + pending.len()).ok(),
            "개월",
        )
    } else if months.is_empty() && unread.is_empty() {
        blank::not_ready(
            "lake 에 커밋된 일봉 달이 없음 — 일봉 적재 전",
            None,
            None,
            "",
        )
    } else if before.is_some() && end < all.len() {
        blank::not_applicable("이 커서보다 앞선 봉 없음 — 저장된 가장 오래된 봉까지 받음")
    } else if !unread.is_empty() {
        blank::error(
            format!(
                "읽지 못한 달·파일 {}건 — 이 종목 봉이 그 달에 있었다면 빠져 있음",
                unread.len()
            ),
            "lake_bars_d1",
            &unread.join("; "),
            None,
        )
    } else {
        blank::not_ready(
            "커밋된 일봉 달에 이 종목 행 없음 — 일봉 적재 전",
            None,
            None,
            "",
        )
    };
    // Why `older_cursor` is null: the page holds no bar, or none lies before it and no older
    // month is still being decoded.
    let older_reason = if days.is_empty() {
        empty_page.clone()
    } else {
        blank::not_applicable("더 앞선 봉 없음 — 이 쪽의 첫 봉이 저장된 가장 오래된 봉")
    };
    let (status, reason) = if !unread.is_empty() {
        (
            SourceStatus::Unreadable,
            Some(format!(
                "읽지 못한 달·파일 {}건 — 그 달의 봉은 빠져 있음",
                unread.len()
            )),
        )
    } else {
        (SourceStatus::Ok, completeness_reason.clone())
    };
    let months_read: Vec<&String> = months.iter().map(|(m, _)| m).collect();
    let mut data = json!({
        "market": inst.market,
        "symbol": inst.symbol,
        "tf": tf.code(),
        "basis": basis,
        "columns": COLUMNS,
        "rows": if completeness == "NOT_READY" { Value::Null } else { Value::Array(rows.clone()) },
        "rows_blank_reason": rows_blank,
        "completeness": completeness,
        "pending_months": pending,
        "completeness_blank_reason": completeness_reason,
        "bar_count": days.len(),
        "total_count": total_seen,
        "last_trade_date": days.last().map(|bar| bar.last_day.clone()),
        "as_of": null,
        "as_of_blank_reason": as_of_blank,
        "received_at": received.and_then(|ns| rfc3339_micros(ns.div_euclid(1_000))),
        "months_read": months_read,
        "unread": unread,
        "schema_versions": schemas,
        "id_schemes": id_schemes,
        "timeframes": timeframes,
        "row_ts": days
            .iter()
            .map(|bar| bar.row.ts_ns.div_euclid(1_000_000_000))
            .collect::<Vec<_>>(),
        "before": before,
        "has_older": older_cursor.is_some(),
        "older_cursor": older_cursor,
        // A committed daily bar (or a roll-up of them) is the lake's; the forming daily bar —
        // and a period that holds it — its minutes' sources' (the five-minute rule).
        "row_sources": days
            .iter()
            .map(|bar| if bar.forming { forming.source } else { Source::Lake.code() })
            .collect::<Vec<_>>(),
        // The newest bar is the forming daily bar, or a period not ended yet (or holding it).
        "forming_last": complete[..end].last().is_some_and(|done| !done),
        "forming_daily": forming.value,
    });
    price_basis.insert_page(&mut data, page_sessions);
    parts.mark("page");
    if rolled {
        data["rollup_rule"] = json!(ROLLUP_RULE);
        data["bar_sessions"] = json!(days.iter().map(|bar| bar.sessions).collect::<Vec<_>>());
        data["bar_last_trade_date"] = json!(
            days.iter()
                .map(|bar| bar.last_day.as_str())
                .collect::<Vec<_>>()
        );
    }
    if with_overlays {
        data["row_complete"] = json!(&complete[from..end]);
        data["overlays"] = if rows.is_empty() || completeness == "NOT_READY" {
            Value::Null
        } else {
            // Every point reads the lane's bars up to its own (from the first
            // bar on the view's basis): a page's values are the ones one long
            // answer gives at the same bars — the bars before the page are its
            // warm-up, read but not returned.
            let lane = &all[..end];
            let complete = &complete[..end];
            // The committed bars of the lane (the forming daily bar, or the period holding
            // it, is the last): what the view, the setup kernels' volume and the lake's
            // gates are aligned with.
            let settled =
                &lane[..lane.len() - usize::from(lane.last().is_some_and(|bar| bar.forming))];
            let plain: Vec<Row> = lane.iter().map(|bar| bar.row).collect();
            let labels: Vec<String> = days.iter().map(|bar| bar.day.clone()).collect();
            // Daily bars carry their ISO week (the market-local trade date's)
            // for the structure overlay's completed-week gaps; one date that
            // does not parse drops them rather than mis-grouping a week.
            let weeks: Option<Vec<i64>> = if tf == Tf::D1 {
                lane.iter().map(|bar| iso_week_key(&bar.day)).collect()
            } else {
                None
            };
            // The instrument's own `edge_stats` read the whole view (through
            // its last bar): the page that ends there carries them; an older
            // page says where they are.
            let newest_page = end == all.len();
            // MEA-16: the session dates of the daily bars and the market's committed
            // summaries (read once per generation); one date that does not parse leaves
            // the overlay blank rather than mis-dating an event.
            let edge_input: Option<EdgeInput> = if tf == Tf::D1 && newest_page {
                lane.iter()
                    .map(|bar| stock_analysis::time::parse_date(&bar.day).ok())
                    .collect::<Option<Vec<i32>>>()
                    .map(|days| {
                        // The setup kernels' volume (owner decision 2026-10-12): the KR regular
                        // session from 2026-09-14; unreadable = every bar unknown, no setup judged.
                        // The three inputs in the order the struct took them, each timed. The
                        // committed bars' (the view's); the forming bar's is unknown (it enters
                        // no overlay).
                        let mut volumes = setups::kernel_volume(
                            &lake,
                            market,
                            &inst.symbol,
                            &days[..settled.len()],
                            &settled.iter().map(|bar| bar.row.volume).collect::<Vec<_>>(),
                            &price_basis,
                        )
                        .unwrap_or_else(|_| vec![None; settled.len()]);
                        volumes.resize(days.len(), None);
                        let kernel_volume = Some(volumes);
                        parts.mark("kernel_volume");
                        let market_stats = stock_analysis::edge::MarketEdgeCache::global()
                            .get(
                                &reads
                                    .root()
                                    .join("data")
                                    .join(stock_analysis::ANALYSIS_LAKE),
                                market,
                            )
                            .map_err(|e| e.to_string());
                        parts.mark("market_edge");
                        // F4's adverse filings (FLOW-1018 §1-5): the lake's feed as of now.
                        let f4 = setups::wall_ns().and_then(|now| {
                            setups::f4_feed(reads.root(), market, &inst.symbol, now)
                        });
                        parts.mark("f4_feed");
                        // FIX-1025 E12: the setups kept this session (judged on its first request).
                        let kept = setups::wall_ns()
                            .ok_or_else(|| "시계를 읽지 못함".to_owned())
                            .and_then(|now| setups::kept_now(reads, inst, now));
                        parts.mark("kept_setups");
                        EdgeInput {
                            market,
                            kernel_volume,
                            days,
                            market_stats,
                            f4,
                            setups: setups::SetupsSource::Kept(kept),
                        }
                    })
            } else {
                None
            };
            parts.mark("edge_input");
            // DAT-13: the instrument's own statistics on its price basis — the
            // view the served bars are (built once, above).
            let edge_basis: Option<&EdgeBasis> = edge_input.as_ref().map(|_| &edge_basis);
            let mut value = completed_overlays_on(
                &plain,
                complete,
                from,
                &labels,
                tf,
                if rolled {
                    "PERIOD_BEFORE_CURRENT_LOCAL_PERIOD"
                } else {
                    "DAILY_LAKE_COMMIT"
                },
                weeks.as_deref(),
                edge_input.as_ref(),
                edge_basis,
                basis_from.min(end),
                single_set_from(settled, from, rolled),
                avwap_anchor,
            );
            parts.mark("completed_overlays_on");
            setups::mark_eligibility(
                &mut value,
                &price_basis,
                settled,
                market,
                &lake,
                &inst.symbol,
            );
            parts.mark("mark_eligibility");
            if let Some((days, sessions)) = &cvd_sessions
                && value.is_object()
            {
                value["cvd"] =
                    cvd::daily_overlay(sessions, days, lane, from, basis_from.min(end), tf);
                parts.mark("cvd_overlay");
            }
            if tf == Tf::D1 && !newest_page && value.get("edge_stats").is_some() {
                value["edge_stats"] = json!({
                    "rule_version": stock_data::edge::stats::EDGE_STATS_RULE,
                    "role": "OBSERVE_ONLY",
                    "blank_reason": "지난 쪽 — 이 종목의 조건부 빈도는 가장 새 봉까지 읽는 첫 쪽에",
                });
            }
            if basis_from >= end {
                value["blank_reason"] = json!(
                    "이 쪽의 봉은 모두 가격 기준 단절 앞 — 겹침은 단절 뒤 봉부터(price_basis.overlay_from)"
                );
            }
            value
        };
    }
    blank::reason_nulls(&mut data, |key: &str| match key {
        "last_trade_date" | "overlays" => empty_page.clone(),
        "received_at" if days.is_empty() => empty_page.clone(),
        "received_at" => blank::unjudgeable(
            "받은 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            "lake D1 available_at",
            "범위 밖",
        ),
        "before" => blank::not_applicable("첫 쪽 — 요청에 before 커서 없음(가장 새 봉부터)"),
        "older_cursor" => older_reason.clone(),
        _ => unstated("ui.instrument_chart.v1", key),
    });
    Ok((
        data,
        std::iter::once(SourceFile {
            name: "lake_bars_d1",
            path,
            mtime: None,
            status,
            blank_reason: reason,
        })
        .chain(forming.files)
        .collect(),
    ))
}

/// `price_basis.code` of a daily-grain answer (module doc "Price basis").
pub const BACK_ADJUSTED: &str = "BACK_ADJUSTED";
/// No ledger row reaches the lane: the stored rows.
pub const RAW_NO_ACTION: &str = "RAW_NO_ACTION";
/// The basis could not be read: the stored rows, and why.
pub const BASIS_UNREADABLE: &str = "UNREADABLE";

/// What a daily-grain answer's bars are on ([`chart_basis`], module doc
/// "Price basis").
#[derive(Debug)]
struct ChartBasis {
    /// [`BACK_ADJUSTED`] · [`RAW_NO_ACTION`] · [`BASIS_UNREADABLE`].
    code: &'static str,
    /// Why the basis is not the one it should be (`UNREADABLE`), or what the
    /// view could not tell.
    blank_reason: Option<String>,
    /// [`Self::blank_reason`] of an `UNREADABLE` basis as a closed-code reason
    /// (`surface_http::blank`): `ERROR` where the ledger, the lineage, a bar or
    /// the view did not read, `NOT_READY` while the month index warms,
    /// `UNJUDGEABLE` without a daily bar — the reason of every cell it leaves
    /// blank.
    cause: Option<Value>,
    /// The request's instant (`DELIVERY` clock).
    as_of_ns: i64,
    /// The view the served rows are (`BACK_ADJUSTED`) or the stored rows'
    /// own (`RAW_NO_ACTION`, multipliers one — its cuts are the MEA-16
    /// breaks); `None` when there is none to state.
    view: Option<Arc<AdjustedSeries>>,
    /// Each assembled daily bar's session date (`Date32`), the view's index.
    days: Vec<i32>,
    /// Why `cuts` is `null`.
    cuts_blank_reason: Option<String>,
    /// `break_marks[]` (module doc), by session (`Date32`) — the view's flags
    /// and applied verdicts, with the verdicts' evidence.
    marks: Vec<(i32, Value)>,
    /// Each assembled daily bar's stored basis (`BACK_ADJUSTED` only — what
    /// tells a migrated provider history from an exchange print).
    bar_basis: Vec<BarBasis>,
    /// The multiplier the `RAW` policy puts on each daily bar (`1 / baked`: it
    /// undoes a migrated bar's provider adjustment) — read only for the minutes
    /// of a `BACK_ADJUSTED` lane that holds migrated bars (`None` otherwise);
    /// `Err` = the kernel could not build it.
    raw_multipliers: Option<Result<Vec<Ratio>, String>>,
}

impl ChartBasis {
    /// The served rows are the back-adjusted view.
    fn back_adjusted(&self) -> Option<&AdjustedSeries> {
        self.view.as_deref().filter(|_| self.code == BACK_ADJUSTED)
    }

    /// The trade date of the first daily bar after the view's last cut — on a
    /// `BACK_ADJUSTED` answer the drawn overlays start there.
    fn overlay_from(&self) -> Option<String> {
        let view = self.back_adjusted()?;
        let cut = view.cuts.last()?;
        self.days
            .get(cut.index)
            .map(|day| stock_analysis::time::date_label(*day))
    }

    /// Records why the basis is `UNREADABLE`: `cause` (a closed-code reason)
    /// and its sentence as [`Self::blank_reason`].
    fn unreadable_because(&mut self, cause: Value) {
        self.blank_reason = cause["text"].as_str().map(str::to_string);
        self.cause = Some(cause);
    }

    /// Why an `UNREADABLE` basis left a cell blank: [`Self::cause`], or its
    /// sentence alone.
    fn unread_cause(&self) -> Value {
        match (&self.cause, &self.blank_reason) {
            (Some(cause), _) => cause.clone(),
            (None, Some(why)) => json!(why),
            (None, None) => unstated("price_basis", "cause"),
        }
    }

    /// Why a cell only a back-adjusted view fills (`policy`, `as_of`,
    /// `lookahead_risk`, `migrated_volume_unverified`, `factor_revision`) is
    /// blank: no ledger row reaches the lane (`RAW_NO_ACTION`, nothing
    /// applied), or the basis could not be read (its cause).
    fn unapplied(&self, key: &str) -> Value {
        if self.code != RAW_NO_ACTION {
            return self.unread_cause();
        }
        blank::not_applicable(match key {
            "policy" => {
                "원가 그대로(RAW_NO_ACTION) — 이 종목에 닿는 기업행위 원장 행이 없어 수정 정책을 쓰지 않음"
            }
            "as_of" => "원가 그대로(RAW_NO_ACTION) — 원장을 적용하지 않아 기준 시각이 쓰이지 않음",
            "lookahead_risk" => {
                "원가 그대로(RAW_NO_ACTION) — 적용한 수정 계수가 없어 선견 위험 판정 대상 아님"
            }
            "migrated_volume_unverified" => {
                "원가 그대로(RAW_NO_ACTION) — 이관 이력 거래량을 수정하지 않음"
            }
            "factor_revision" => "원가 그대로(RAW_NO_ACTION) — 적용한 수정 계수 없음",
            _ => "원가 그대로(RAW_NO_ACTION) — 수정 계수를 적용하지 않음",
        })
    }

    /// Why `price_basis.overlay_from` is blank: a back-adjusted view without a
    /// cut (the overlays read every bar), the stored rows (`RAW_NO_ACTION`:
    /// the overlays they always had), or a basis that could not be read.
    fn overlay_from_reason(&self) -> Value {
        match self.back_adjusted() {
            Some(view) if view.cuts.is_empty() => {
                blank::not_applicable("가격 기준 단절 없음 — 겹침은 받은 봉 전체로 계산")
            }
            Some(_) => blank::unjudgeable(
                "마지막 단절 봉의 거래일이 뷰 거래일 목록 밖",
                "price_basis view days",
                "범위 밖",
            ),
            None if self.code == RAW_NO_ACTION => blank::not_applicable(
                "원가 그대로(RAW_NO_ACTION) — 겹침 시작점을 단절로 옮기지 않음(저장 봉 전체로 계산)",
            ),
            None => self.unread_cause(),
        }
    }

    /// Why `break_marks` is blank: there is no view to mark — the basis could
    /// not be read (its cause), or the view of the stored rows could not be
    /// built (what `cuts_blank_reason` states).
    fn marks_reason(&self) -> Value {
        if self.code == BASIS_UNREADABLE {
            return self.unread_cause();
        }
        let why = self
            .cuts_blank_reason
            .as_deref()
            .unwrap_or("가격 기준 뷰를 만들지 못함");
        blank::error(
            format!("가격 기준 뷰가 없어 큰 변동 표지 없음 — {why}"),
            "stock_data::adjust::view",
            why,
            None,
        )
    }

    /// `price_basis`, `factor_revision`, `applied_actions[]`, `cuts[]` and
    /// `cuts_blank_reason` of the answer `data`.
    fn insert_into(&self, data: &mut Value) {
        use stock_analysis::price_basis::POLICY;
        use stock_analysis::time::iso_utc;
        let back = self.back_adjusted();
        let text = match self.code {
            BACK_ADJUSTED => {
                "수정주가 — 지금 아는 기업행위(분할·병합 등) 계수로 마지막 봉 기준에 맞춤 · 거래량은 같은 배수로 나눔"
            }
            RAW_NO_ACTION => "원가 그대로 — 이 종목에 닿는 기업행위 원장 행 없음",
            _ => "가격 기준 미확인 — 저장 봉 그대로(원가·이관 수정 이력이 섞였을 수 있음)",
        };
        let mut basis = json!({
            "code": self.code,
            "text": text,
            "policy": back.map(|_| POLICY.basis.code()),
            "rule": PRICE_POLICY_RULE,
            // The instant matters only to a view that applied the ledger.
            "as_of": back.map(|_| iso_utc(self.as_of_ns)),
            "lookahead_risk": back.map(|view| view.lookahead_risk),
            "migrated_volume_unverified": back.map(|view| view.migrated_volume_unverified),
            "overlay_from": self.overlay_from(),
            "blank_reason": self.blank_reason,
        });
        blank::reason_nulls(&mut basis, |key: &str| match key {
            "policy" | "as_of" | "lookahead_risk" | "migrated_volume_unverified" => {
                self.unapplied(key)
            }
            "overlay_from" => self.overlay_from_reason(),
            _ => unstated("price_basis", key),
        });
        data["price_basis"] = basis;
        data["factor_revision"] = json!(back.map(|view| view.factor_revision.as_str()));
        if back.is_none() {
            data["factor_revision_blank_reason"] = self.unapplied("factor_revision");
        }
        data["applied_actions"] = json!(
            back.map(|view| {
                view.applied
                    .iter()
                    .filter_map(|i| view.actions.get(*i))
                    .map(action_value)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        );
        data["cuts"] = match &self.view {
            Some(view) => json!(
                view.cuts
                    .iter()
                    .map(|cut| cut_value(cut, &self.days))
                    .collect::<Vec<_>>()
            ),
            None => Value::Null,
        };
        data["cuts_blank_reason"] = json!(self.cuts_blank_reason);
        data["break_marks"] = match &self.view {
            Some(_) => json!(
                self.marks
                    .iter()
                    .map(|(_, mark)| mark.clone())
                    .collect::<Vec<_>>()
            ),
            None => Value::Null,
        };
        if self.view.is_none() {
            data["break_marks_blank_reason"] = self.marks_reason();
        }
    }
}

impl ChartBasis {
    /// [`Self::insert_into`] for a daily-grain page whose bars hold the
    /// sessions `page` (`Date32`, first and last; `None` = no bar served):
    /// `cuts[]` and `break_marks[]` that fall on those sessions, and
    /// `applied_actions[]` the factors that moved one of its bars (ex-date
    /// after its first session) — the whole view's, read on the page.
    fn insert_page(&self, data: &mut Value, page: Option<(i32, i32)>) {
        self.insert_into(data);
        let on_page = |day: i32| page.is_some_and(|(first, last)| first <= day && day <= last);
        if let Some(view) = &self.view {
            data["cuts"] = json!(
                view.cuts
                    .iter()
                    .filter(|cut| self.days.get(cut.index).is_some_and(|day| on_page(*day)))
                    .map(|cut| cut_value(cut, &self.days))
                    .collect::<Vec<_>>()
            );
            data["break_marks"] = json!(
                self.marks
                    .iter()
                    .filter(|(day, _)| on_page(*day))
                    .map(|(_, mark)| mark.clone())
                    .collect::<Vec<_>>()
            );
        }
        if let Some(view) = self.back_adjusted() {
            data["applied_actions"] = json!(
                view.applied
                    .iter()
                    .filter_map(|i| view.actions.get(*i))
                    .filter(|action| {
                        action
                            .ex_date
                            .zip(page)
                            .is_some_and(|(ex, (first, _))| ex > first)
                    })
                    .map(action_value)
                    .collect::<Vec<_>>()
            );
        }
    }
}

/// `break_marks[]` of `view` (module doc): every flag and every applied
/// verdict, by the session of the bar after the break, with the verdict's
/// evidence from `ledger` when it was read with it.
fn break_marks(
    view: &AdjustedSeries,
    days: &[i32],
    ledger: &stock_analysis::price_basis::Ledger,
) -> Vec<(i32, Value)> {
    use stock_analysis::time::{date_label, iso_utc};
    let ratio = |index: usize| -> Option<f64> {
        let now = view.bars.get(index)?.bar.close().raw() as f64;
        let before = view.bars.get(index.checked_sub(1)?)?.bar.close().raw() as f64;
        (before > 0.0)
            .then(|| (now / before * 10_000.0).round() / 10_000.0)
            .filter(|r| r.is_finite())
    };
    let verdict_value = |verdict_id: &str, kind: BreakVerdictKind| {
        let evidence = ledger.evidence(verdict_id);
        let mut verdict = json!({
            "verdict": kind.code(),
            "verdict_id": verdict_id,
            "evidence_url": evidence.map(|e| e.evidence_url.as_str()),
            "evidence_kind": evidence.map(|e| e.evidence_kind.as_str()),
            "evidence_summary": evidence.map(|e| e.evidence_summary.as_str()),
            "confidence": evidence.map(|e| e.confidence.as_str()),
            "checker": evidence.map(|e| e.checker.as_str()),
            "id_resolved_at": evidence.map(|e| e.id_resolved_at.as_str()),
            "checked_at": evidence.map(|e| iso_utc(e.checked_at_ns)),
        });
        // The evidence is the ledger's, read with the verdicts when it has a row for this one.
        blank::reason_nulls(&mut verdict, |key: &str| match key {
            "evidence_url" | "evidence_kind" | "evidence_summary" | "confidence" | "checker"
            | "id_resolved_at" | "checked_at" => blank::unjudgeable(
                format!(
                    "판정 {verdict_id} 의 근거 행이 원장(break_verdicts.v1)에 없음 — 판정만 있음"
                ),
                "break_verdicts.v1 evidence",
                "근거 행 없음",
            ),
            _ => unstated("break_marks verdict", key),
        });
        verdict
    };
    let mut out: Vec<(usize, i32, Value)> = Vec::new();
    let mut mark = |index: usize, status: &str, text: String, verdict: Value| {
        if let Some(day) = days.get(index) {
            let mut value = json!({
                "trade_date": date_label(*day),
                "status": status,
                "text": text,
                "close_ratio": ratio(index),
                "verdict": verdict,
            });
            blank::reason_nulls(&mut value, |key: &str| match key {
                "close_ratio" if index == 0 => {
                    blank::not_applicable("뷰의 첫 봉 — 비교할 직전 종가 없음")
                }
                "close_ratio" => blank::unjudgeable(
                    "직전 종가가 0 이하이거나 종가 비가 유한하지 않음",
                    "가격 기준 뷰 종가",
                    "0 이하·유한하지 않음",
                ),
                "verdict" => blank::not_ready(
                    "팩트체크 판정 전(검증 대기) — 판정·근거 없음",
                    None,
                    None,
                    "",
                ),
                _ => unstated("break_marks", key),
            });
            out.push((index, *day, value));
        }
    };
    for flag in &view.flags {
        match &flag.reason {
            FlagReason::PendingVerification => mark(
                flag.index,
                "PENDING_VERIFICATION",
                "검증 대기 — 원장이 설명하지 못하는 큰 하루 변동, 팩트체크 전(자르지 않고 이어 그림)"
                    .to_string(),
                Value::Null,
            ),
            FlagReason::ActionNotInLedger { verdict_id, kind } => mark(
                flag.index,
                "ACTION_NOT_IN_LEDGER",
                format!(
                    "검증됨: 기업행위({}) — 원장에 수정 계수 없음(이어 그림)",
                    kind.code()
                ),
                verdict_value(verdict_id, *kind),
            ),
        }
    }
    for verdict in &view.verdicts {
        let (status, text) = match verdict.kind {
            BreakVerdictKind::RealMove => {
                ("VERIFIED_REAL_MOVE", "검증됨: 실제 시장 움직임(이어 그림)")
            }
            BreakVerdictKind::DataError => (
                "VERIFIED_DATA_ERROR",
                "검증됨: 데이터 오류 — 봉 정정 전까지 이 자리에서 단절",
            ),
            BreakVerdictKind::IdentityChange => (
                "VERIFIED_IDENTITY_CHANGE",
                "검증됨: 회사 교체 — 이 세션 앞 봉은 다른 증권(이어 그리지 않음)",
            ),
            // An action kind is the flag's mark (above).
            _ => continue,
        };
        mark(
            verdict.index,
            status,
            text.to_string(),
            verdict_value(&verdict.verdict_id, verdict.kind),
        );
    }
    out.sort_by_key(|(index, _, _)| *index);
    out.into_iter()
        .map(|(_, day, value)| (day, value))
        .collect()
}

/// One `applied_actions[]` entry.
fn action_value(action: &stock_data::adjust::ResolvedAction) -> Value {
    use stock_analysis::time::date_label;
    let mut value = json!({
        "kind": action.kind.code(),
        "ex_date": action.ex_date.map(date_label),
        "price_factor": action.price_factor.map(|f| f.to_string()),
        "status": action.status.code(),
        "sources": action.sources,
    });
    // The resolved action's own blanks (`stock_data::adjust::ResolvedAction`): no source
    // stated an ex-date, or the resolution left no factor.
    blank::reason_nulls(&mut value, |key: &str| match key {
        "ex_date" => blank::unjudgeable(
            match action.record_date {
                Some(day) => format!(
                    "효력일(ex-date) 미기재 — 기준일 {} 로 자리 잡음",
                    date_label(day)
                ),
                None => "효력일·기준일 모두 미기재".to_string(),
            },
            "corporate_actions ex_date",
            "미기재",
        ),
        "price_factor" => blank::unjudgeable(
            format!("수정 계수 없음 — 해석 상태 {}", action.status.code()),
            "corporate_actions",
            "계수 없음",
        ),
        _ => unstated("applied_actions", key),
    });
    value
}

/// One `cuts[]` entry: the first bar after the cut, why, and the action it
/// names (`ACTION_WITHOUT_FACTOR` · `FACTOR_OUT_OF_RANGE`).
fn cut_value(cut: &SeriesCut, days: &[i32]) -> Value {
    use stock_analysis::time::date_label;
    let (code, text, action) = match &cut.reason {
        CutReason::UnknownBasis => (
            "UNKNOWN_BASIS",
            "가격 기준을 알 수 없는 봉(이관 계보 미확인) — 앞뒤를 잇지 않음".to_string(),
            None,
        ),
        CutReason::ActionWithoutFactor {
            kind,
            ex_date,
            status,
        } => (
            "ACTION_WITHOUT_FACTOR",
            format!(
                "계수 없는 기업행위({} · {status}) — 앞뒤 가격 기준이 다름",
                kind.code()
            ),
            Some((kind.code(), *ex_date, Some(status.as_str()))),
        ),
        CutReason::UnexplainedBreak => (
            "UNEXPLAINED_BREAK",
            "어떤 세션도 낼 수 없는 종가 비 — 원장으로 설명되지 않는 단절".to_string(),
            None,
        ),
        CutReason::VerifiedDataError { .. } => (
            "VERIFIED_DATA_ERROR",
            "팩트체크로 확인된 데이터 오류 봉 — 정정 전까지 앞뒤를 잇지 않음".to_string(),
            None,
        ),
        CutReason::VerifiedIdentityChange { .. } => (
            "VERIFIED_IDENTITY_CHANGE",
            "팩트체크로 확인된 회사 교체 — 이 세션 앞의 봉은 다른 증권이라 잇지 않음".to_string(),
            None,
        ),
        CutReason::FactorOutOfRange { kind, ex_date } => (
            "FACTOR_OUT_OF_RANGE",
            format!(
                "계수 사슬이 고정소수 범위 밖({}) — 그 앞은 이어 붙이지 않음",
                kind.code()
            ),
            Some((kind.code(), *ex_date, None)),
        ),
    };
    let mut value = json!({
        "trade_date": days.get(cut.index).map(|day| date_label(*day)),
        "reason": code,
        "text": text,
        "action_kind": action.map(|(kind, _, _)| kind),
        "ex_date": action.map(|(_, ex, _)| date_label(ex)),
        "status": action.and_then(|(_, _, status)| status),
    });
    blank::reason_nulls(&mut value, |key: &str| match key {
        "trade_date" => blank::unjudgeable(
            "단절 봉의 거래일이 뷰 거래일 목록 밖",
            "price_basis view days",
            "범위 밖",
        ),
        "action_kind" | "ex_date" => blank::not_applicable(format!(
            "{code} 단절 — 기업행위 단절이 아니라 행위 종류·효력일 없음"
        )),
        "status" if action.is_some() => blank::not_applicable(format!(
            "{code} 단절 — 해석 상태는 계수 없는 기업행위(ACTION_WITHOUT_FACTOR)에만"
        )),
        "status" => blank::not_applicable(format!(
            "{code} 단절 — 기업행위 단절이 아니라 해석 상태 없음"
        )),
        _ => unstated("cuts", key),
    });
    value
}

/// A served row as the view's input bar (its own scale, turnover kept).
fn view_bar(row: &Row) -> Result<Bar, String> {
    let price = |raw: i64| Price::new(raw, row.scale).map_err(|e| e.to_string());
    Bar::with_turnover(
        row.ts_ns,
        price(row.open)?,
        price(row.high)?,
        price(row.low)?,
        price(row.close)?,
        row.volume,
        row.turnover(),
    )
    .map_err(|e| e.to_string())
}

/// The price basis of `symbol`'s assembled daily bars `all` (with their
/// `source_id`s `sources`, from the months `months`) as of now — module doc
/// "Price basis". Builds the lane's view **once**: when a ledger row reaches
/// the lane and the view reads, its bars are written into `all` (prices on the
/// last bar's basis, volume by the same multiplier, turnover at the view's
/// scale) and the answer is `BACK_ADJUSTED`; a lane no row reaches keeps its
/// stored rows (`RAW_NO_ACTION`, its view only names the MEA-16 breaks);
/// a ledger, lineage or view that cannot be read keeps the stored rows and
/// says why (`UNREADABLE`). The second value is what `edge_stats` reads — the
/// same view, never a second one.
fn chart_basis(
    lake: &Path,
    market: &'static str,
    symbol: &str,
    all: &mut [DayBar],
    sources: &[String],
    months: &[(String, Arc<Month>)],
    minutes: bool,
) -> (ChartBasis, EdgeBasis) {
    use stock_analysis::price_basis::{BasisCache, as_of, bar_date, observed_sessions, view};
    let id = market_id(market);
    let now_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(i64::MAX);
    let at = as_of(id, now_ns);
    let mut out = ChartBasis {
        code: BASIS_UNREADABLE,
        blank_reason: None,
        cause: None,
        as_of_ns: now_ns,
        view: None,
        days: Vec::new(),
        cuts_blank_reason: None,
        marks: Vec::new(),
        bar_basis: Vec::new(),
        raw_multipliers: None,
    };
    let ledger = match BasisCache::global().ledger(lake, id) {
        Ok(ledger) => ledger,
        Err(why) => {
            let why = why.to_string();
            out.unreadable_because(blank::error(
                format!("기업행위 원장을 읽을 수 없어 저장 봉 그대로 — {why}"),
                "corporate_actions",
                &why,
                None,
            ));
            out.cuts_blank_reason = Some("가격 기준을 정할 수 없어 단절 목록 없음".to_string());
            return (out, EdgeBasis::Unreadable(why));
        }
    };
    let reached = sources.len() == all.len()
        && all
            .last()
            .is_some_and(|last| ledger.for_ticker(symbol, last.row.ts_ns).is_some());
    let days: Result<Vec<i32>, String> = all
        .iter()
        .map(|bar| {
            stock_analysis::time::parse_date(&bar.day)
                .map_err(|e| format!("거래일 {} — {e}", bar.day))
        })
        .collect();
    let bars: Result<Vec<Bar>, String> = all.iter().map(|bar| view_bar(&bar.row)).collect();
    let (days, bars) = match (days, bars) {
        (Ok(days), Ok(bars)) => (days, bars),
        (Err(why), _) | (_, Err(why)) => {
            let why = format!("봉을 가격 기준 뷰에 넣을 수 없음 — {why}");
            out.cuts_blank_reason = Some(why.clone());
            if reached {
                out.unreadable_because(blank::error(
                    format!("{why} · 저장 봉 그대로"),
                    "lake D1 bars",
                    &why,
                    None,
                ));
                let edge = EdgeBasis::Viewed {
                    view: Err(why),
                    days: Vec::new(),
                    lineage_error: None,
                    as_of: at,
                };
                return (out, edge);
            }
            out.code = RAW_NO_ACTION;
            return (out, EdgeBasis::Unreached(None));
        }
    };
    if !reached {
        // No row reaches the lane: the stored rows are the view (multipliers
        // one, `sessions` unread) — only its KR MEA-16 breaks and its break
        // marks (the verdicts reach it by the same ticker windows) are stated.
        out.code = RAW_NO_ACTION;
        match view(symbol, id, &bars, &days, None, &ledger, &[], &at) {
            Ok(series) => {
                out.marks = break_marks(&series, &days, &ledger);
                out.view = Some(Arc::new(series));
            }
            Err(why) => out.cuts_blank_reason = Some(format!("단절을 셀 수 없음 — {why}")),
        }
        out.days = days;
        // The instrument's own statistics read this view too, with the verdicts that reach
        // the lane (SB-14, 2026-10-12: they read the stored bars without them).
        let edge = EdgeBasis::Unreached(out.view.clone().map(|view| (view, out.days.clone())));
        return (out, edge);
    }
    let partitions: Vec<(String, u64)> = months
        .iter()
        .map(|(month, held)| (format!("market={market}/tf=D1/{month}"), held.generation))
        .collect();
    let lineage = BasisCache::global()
        .lineage(lake, &partitions)
        .map_err(|why| why.to_string());
    let sessions = observed_sessions(months.iter().map(|(_, held)| &held.sessions[..]));
    // DAT-13c: each bar's receipt day (a migrated history is adjusted through
    // the day it was received, as the market cross-section reads it).
    // A receipt instant the market cannot date falls back to the bar's own day.
    let received: Vec<i32> = all
        .iter()
        .zip(&days)
        .map(|(bar, day)| match bar_date(id, bar.row.available_ns) {
            i32::MIN => *day,
            on => on,
        })
        .collect();
    let bar_basis: Vec<BarBasis> = match &lineage {
        Ok(lineage) => {
            let names: Vec<&str> = sources.iter().map(String::as_str).collect();
            lineage.basis_received(&days, &names, &received)
        }
        Err(_) => vec![BarBasis::Unknown; bars.len()],
    };
    let viewed = view(
        symbol,
        id,
        &bars,
        &days,
        Some(&bar_basis),
        &ledger,
        &sessions,
        &at,
    )
    .map(Arc::new)
    .map_err(|why| why.to_string());
    match (&viewed, &lineage) {
        (Ok(series), Ok(_)) if series.bars.len() == all.len() => {
            for (bar, adjusted) in all.iter_mut().zip(&series.bars) {
                let b = &adjusted.bar;
                bar.row.open = b.open().raw();
                bar.row.high = b.high().raw();
                bar.row.low = b.low().raw();
                bar.row.close = b.close().raw();
                bar.row.volume = b.volume();
                bar.row.turnover_raw = b.turnover().unwrap_or(NO_TURNOVER);
                bar.row.scale = series.scale;
            }
            out.code = BACK_ADJUSTED;
            out.marks = break_marks(series, &days, &ledger);
            out.view = Some(Arc::clone(series));
            // The minutes are exchange prints: on a migrated session their
            // multiple is the view's numerator alone (module notes, "Price
            // basis of the minutes") — the `RAW` policy's multiplier is the
            // migrated bar's `1 / baked`, the kernel's own, never a factor
            // made here.
            if minutes && bar_basis.iter().any(|b| b.adjusted_through().is_some()) {
                let (instrument, rows) = all
                    .last()
                    .and_then(|last| ledger.for_ticker(symbol, last.row.ts_ns))
                    .unwrap_or((symbol, &[]));
                let stored: Vec<SeriesBar> = bars
                    .iter()
                    .zip(&days)
                    .zip(&bar_basis)
                    .map(|((bar, date), basis)| SeriesBar {
                        date: *date,
                        bar: *bar,
                        basis: *basis,
                    })
                    .collect();
                out.raw_multipliers = Some(
                    adjust_series(
                        instrument,
                        id,
                        &stored,
                        rows,
                        // Verdicts move no multiplier (they only cut or flag).
                        &[],
                        &at,
                        &sessions,
                        &PricePolicy {
                            basis: PriceBasis::Raw,
                            extra_scale: 0,
                        },
                        &ResolveConfig::default(),
                    )
                    .map(|raw| raw.bars.iter().map(|bar| bar.multiplier).collect())
                    .map_err(|why| why.to_string()),
                );
            }
            out.bar_basis = bar_basis;
        }
        (Ok(series), Ok(_)) => {
            out.unreadable_because(blank::error(
                format!(
                    "가격 기준 뷰의 봉 수({})가 저장 봉 수({})와 달라 저장 봉 그대로",
                    series.bars.len(),
                    all.len()
                ),
                "stock_data::adjust::view",
                "봉 수 불일치",
                None,
            ));
            out.cuts_blank_reason = out.blank_reason.clone();
        }
        (Ok(_), Err(why)) => {
            out.unreadable_because(blank::error(
                format!(
                    "이관 계보를 읽을 수 없어 봉마다 가격 기준을 정하지 못함 — 저장 봉 그대로 — {why}"
                ),
                "migration lineage",
                why,
                None,
            ));
            out.cuts_blank_reason =
                Some("봉마다 가격 기준을 정하지 못함(전 구간 단절)".to_string());
        }
        (Err(why), _) => {
            out.unreadable_because(blank::error(
                format!("가격 기준 뷰를 만들 수 없어 저장 봉 그대로 — {why}"),
                "stock_data::adjust::view",
                why,
                None,
            ));
            out.cuts_blank_reason = out.blank_reason.clone();
        }
    }
    out.days = days.clone();
    let edge = EdgeBasis::Viewed {
        view: viewed,
        days,
        lineage_error: lineage.err(),
        as_of: at,
    };
    (out, edge)
}

#[cfg(test)]
mod verdict_window_tests {
    use super::*;
    use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

    fn kr_row(day: &str, close: i64) -> BarRow {
        let at = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_nanos_opt()
            .unwrap();
        BarRow {
            instrument_id: "005930".to_string(),
            market: "KR".to_string(),
            ts_ns: at,
            open: close,
            high: close + 100,
            low: close - 100,
            close,
            price_scale: 0,
            volume: 1_000,
            turnover: Some(close * 1_000),
            pit_available_at_ns: at + 8 * 3_600_000_000_000,
            quality: "HEALTHY".to_string(),
            source_id: "krx_openapi".to_string(),
            revision: 0,
            ingested_at_ns: Some(at + 8 * 3_600_000_000_000),
        }
    }

    /// 11-02: a cold index — every AI bundle's own, the report worker's first — read the newest
    /// month alone (`SYNC_MONTHS`) and the setup verdict judged it as the whole history
    /// (`BARS_SHORT_FOR_SETUP:20/60` on every name). The verdict's window reads every month of the
    /// window now, cold or not, and starts no warmer; the chart's own read keeps its one cold month.
    #[test]
    fn a_cold_index_reads_the_verdicts_whole_window() {
        let dir = std::env::temp_dir().join(format!("verdict-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lake = dir.join("canonical");
        std::fs::create_dir_all(&lake).unwrap();
        for (period, days) in [
            ("2026-07", ["2026-07-01", "2026-07-02"]),
            ("2026-08", ["2026-08-03", "2026-08-04"]),
            ("2026-09", ["2026-09-01", "2026-09-02"]),
        ] {
            let mut rows: Vec<BarRow> = days.iter().map(|day| kr_row(day, 70_000)).collect();
            rows.sort_by_key(BarRow::key);
            LakeWriter::new(&lake, "verdict-window")
                .commit(&CommitUnit {
                    partition: format!("market=KR/tf=D1/period={period}"),
                    rows,
                    source_revisions: vec!["id-scheme:raw".to_string()],
                })
                .unwrap();
        }
        let listing = scan(&lake, "KR").unwrap();
        assert_eq!(listing.len(), 3);

        let cold = D1Index::default();
        let chart_read = cold.find(&lake, "KR", "005930", &listing, usize::MAX);
        assert_eq!(
            chart_read.months.len(),
            SYNC_MONTHS,
            "the chart's cold read"
        );
        assert_eq!(chart_read.pending.len(), 2);

        let cold = D1Index::default();
        let window = cold.find_window(&lake, "KR", &listing, VERDICT_MONTHS);
        assert!(window.pending.is_empty(), "{:?}", window.pending);
        assert!(window.unread.is_empty(), "{:?}", window.unread);
        assert_eq!(window.months.len(), 3);
        let lane = assemble(window, "KR", "005930");
        assert_eq!(lane.all.len(), 6, "every month's bars of the window");
        assert!(
            !cold.warming.iter().any(|flag| flag.load(Ordering::Acquire)),
            "no warmer started"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod completion_tests {
    use super::*;

    fn row(index: i64) -> Row {
        let close = 100_000 + index * 100;
        Row {
            ts_ns: index * 60_000_000_000,
            open: close,
            high: close + 1_000,
            low: close - 1_000,
            close,
            volume: 1_000,
            turnover_raw: NO_TURNOVER,
            available_ns: (index + 1) * 60_000_000_000,
            revision: 1,
            scale: 0,
            quality: 0,
            source: NO_SOURCE,
        }
    }

    /// A month's rows read back from the coded form are the rows decoded, value
    /// for value — from the start, from any row (the checkpoint before it), in
    /// reverse — whatever they hold: a bar start off a whole second or before
    /// 1970, a spread past i32 ticks as the US yfinance-adjusted reverse-split
    /// histories have, every extreme of an i64, a revision or quality past a
    /// byte, 70,000 availabilities. A daily month's rows code to under half the
    /// 48 bytes a row the month index held them at until 2026-11-04.
    #[test]
    fn coded_rows_read_back_as_the_rows_decoded() {
        let mut rows: Vec<Row> = (0..70_000).map(row).collect();
        rows[1].ts_ns += 1;
        rows[2].high = rows[2].close + i64::from(i32::MAX) + 1;
        rows[3].low = rows[3].close - i64::from(i32::MAX) - 2;
        rows[4].close = 4_252_499_968_000_000;
        rows[4].open = 7_912_687_534_080_000;
        rows[5].revision = 256;
        rows[6].quality = 256;
        rows[7].turnover_raw = 8_778_082_507_000;
        rows[8].ts_ns = -60_000_000_000;
        rows[9] = Row {
            ts_ns: i64::MIN,
            open: i64::MAX,
            high: i64::MIN,
            low: i64::MAX,
            close: i64::MIN,
            volume: i64::MAX,
            turnover_raw: i64::MAX,
            available_ns: i64::MIN,
            revision: u32::MAX,
            scale: u8::MAX,
            quality: u16::MAX,
            source: NO_SOURCE,
        };
        rows[10].ts_ns = i64::MAX;
        rows[11].ts_ns = -1;
        let month = Month {
            generation: 1,
            schema: String::new(),
            id_schemes: Vec::new(),
            quarantined: Vec::new(),
            qualities: Vec::new(),
            sources: Vec::new(),
            sessions: Box::new([]),
            index: HashMap::from([(Arc::from("X"), (0, u32::try_from(rows.len()).unwrap()))]),
            rows: code(&rows),
            plan: None,
        };
        assert!(matches!(month.rows, Stored::Coded { .. }));
        for i in [0, 1, 9, 10, 11, 31, 32, 33, 63, 64, 69_998, 69_999] {
            assert_eq!(
                format!("{:?}", rows[i]),
                format!("{:?}", month.row(i)),
                "row {i}"
            );
            let from: Vec<Row> = month.rows_in(i, rows.len().min(i + 40));
            for (k, got) in from.iter().enumerate() {
                assert_eq!(
                    format!("{:?}", rows[i + k]),
                    format!("{got:?}"),
                    "row {i}+{k}"
                );
            }
        }
        let back: Vec<Row> = month.of("X").collect();
        assert_eq!(back.len(), rows.len());
        for (i, (a, b)) in rows.iter().zip(&back).enumerate() {
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "row {i}");
        }
        let reversed: Vec<Row> = month.of("X").rev().collect();
        assert_eq!(
            format!("{:?}", reversed[0]),
            format!("{:?}", rows[rows.len() - 1])
        );
        assert_eq!(month.of("X").len(), rows.len());
        assert_eq!(month.of("Y").len(), 0);
        assert!(month.row_bytes() < rows.len() * std::mem::size_of::<Row>());

        // A daily month as the lake holds one: 2,500 instruments, 21 sessions each, prices
        // walking a few ticks, volumes and turnovers of a listed stock, one availability a
        // session.
        let mut daily = Vec::new();
        for instrument in 0..2_500_i64 {
            let mut close = 10_000 + instrument * 37;
            for day in 0..21_i64 {
                close += (day * 7 + instrument) % 61 - 30;
                let volume = 150_000 + (instrument * 7_919 + day * 104_729) % 900_000;
                daily.push(Row {
                    ts_ns: (1_790_000_000 + day * 86_400) * 1_000_000_000,
                    open: close - 20,
                    high: close + 90,
                    low: close - 110,
                    close,
                    volume,
                    turnover_raw: volume * close,
                    available_ns: (1_790_030_000 + day * 86_400) * 1_000_000_000,
                    revision: 0,
                    scale: 0,
                    quality: 0,
                    source: 0,
                });
            }
        }
        let coded = code(&daily);
        let month = Month {
            rows: coded,
            index: HashMap::from([(Arc::from("A"), (0, u32::try_from(daily.len()).unwrap()))]),
            ..month
        };
        assert_eq!(
            format!("{:?}", month.of("A").collect::<Vec<Row>>()),
            format!("{daily:?}")
        );
        let per_row = month.row_bytes() as f64 / daily.len() as f64;
        assert!(per_row < 24.0, "{per_row:.1} bytes a row");
    }

    /// What a daily chart's read of one instrument costs over coded months: 406 months (both
    /// markets' history, 2026-11-03) of 2,500 instruments × 21 sessions each, one instrument's
    /// rows read from each — against the same rows kept plain. Timing only:
    /// `cargo test -p stock-host --lib coded_months_read_one_instrument -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing (--ignored --nocapture)"]
    fn coded_months_read_one_instrument() {
        let month_of = |rows: Stored, index: HashMap<Arc<str>, (u32, u32)>| Month {
            generation: 1,
            schema: String::new(),
            id_schemes: Vec::new(),
            quarantined: Vec::new(),
            qualities: Vec::new(),
            sources: Vec::new(),
            sessions: Box::new([]),
            index,
            rows,
            plan: None,
        };
        let mut daily = Vec::new();
        let mut index = HashMap::new();
        for instrument in 0..2_500_i64 {
            let start = u32::try_from(daily.len()).unwrap();
            let mut close = 10_000 + instrument * 37;
            for day in 0..21_i64 {
                close += (day * 7 + instrument) % 61 - 30;
                let volume = 150_000 + (instrument * 7_919 + day * 104_729) % 900_000;
                daily.push(Row {
                    ts_ns: (1_790_000_000 + day * 86_400) * 1_000_000_000,
                    open: close - 20,
                    high: close + 90,
                    low: close - 110,
                    close,
                    volume,
                    turnover_raw: volume * close,
                    available_ns: (1_790_030_000 + day * 86_400) * 1_000_000_000,
                    revision: 0,
                    scale: 0,
                    quality: 0,
                    source: 0,
                });
            }
            index.insert(Arc::from(format!("I{instrument}")), (start, 21));
        }
        let coded = month_of(code(&daily), index.clone());
        let plain = month_of(Stored::Plain(daily.clone().into_boxed_slice()), index);
        for (name, month) in [("coded", &coded), ("plain", &plain)] {
            let started = std::time::Instant::now();
            let mut rows = 0;
            for _ in 0..406 {
                rows += month.of("I1234").filter(|r| r.close != 0).count();
            }
            eprintln!(
                "{name}: one instrument over 406 months {rows} rows in {:?} · {} bytes a month",
                started.elapsed(),
                month.row_bytes()
            );
        }
    }

    /// A lane the lake holds at two scales (a US name that traded under $1) draws the overlays of
    /// the same lane at its largest scale — no blank (lead a2 10-20, IRWD).
    #[test]
    fn a_lane_at_two_scales_is_read_at_its_largest() {
        let one: Vec<Row> = (0..132).map(|i| Row { scale: 2, ..row(i) }).collect();
        let mut mixed = one.clone();
        for r in &mut mixed[..60] {
            *r = Row {
                open: r.open / 10,
                high: r.high / 10,
                low: r.low / 10,
                close: r.close / 10,
                scale: 1,
                ..*r
            };
        }
        let labels: Vec<String> = (0..one.len()).map(|i| format!("bar-{i}")).collect();
        let complete = vec![true; one.len()];
        let lifted = at_scale(&mixed, 2).expect("lift");
        assert!(lifted.iter().all(|r| r.scale == 2));
        assert_eq!(lifted[0].close, one[0].close);
        let want = completed_overlays(&one, &complete, 0, &labels, Tf::D1, "fixture", None, None);
        let got = completed_overlays(&mixed, &complete, 0, &labels, Tf::D1, "fixture", None, None);
        assert!(got.get("blank_reason").is_none_or(Value::is_null), "{got}");
        for key in ["ma", "rsi", "bollinger"] {
            assert_eq!(got[key], want[key], "{key}");
        }
    }

    #[test]
    fn incomplete_middle_and_tail_leave_completed_geometry_unchanged() {
        let rows: Vec<Row> = (0..132).map(row).collect();
        let labels: Vec<String> = (0..rows.len()).map(|i| format!("bar-{i}")).collect();
        let mut complete = vec![true; rows.len()];
        complete[64] = false;
        complete[131] = false;
        let before =
            completed_overlays(&rows, &complete, 0, &labels, Tf::M1, "fixture", None, None);
        let mut poisoned = rows.clone();
        for i in [64, 131] {
            poisoned[i].high = 90_000_000;
            poisoned[i].close = 90_000_000;
            poisoned[i].volume = 900_000_000;
        }
        let after = completed_overlays(
            &poisoned,
            &complete,
            0,
            &labels,
            Tf::M1,
            "fixture",
            None,
            None,
        );
        for key in [
            "ma",
            "bollinger",
            "change_pct",
            "volume_profile",
            "swings",
            "zones",
            "structure",
        ] {
            assert_eq!(before[key], after[key], "{key}");
        }
        assert_eq!(before["input_basis"]["completed_count"], 130);
        assert_eq!(
            before["input_basis"]["completed_sha256"],
            after["input_basis"]["completed_sha256"]
        );
        assert_ne!(
            before["input_basis"]["input_sha256"],
            after["input_basis"]["input_sha256"]
        );
        for i in [64, 131] {
            assert!(before["change_pct"][i].is_null());
            assert!(before["ma"][0]["values"][i].is_null());
            assert!(before["bollinger"]["mid"][i].is_null());
        }
        // The change after the omitted middle candle uses the previous
        // completed close, and pivots keep original display labels.
        assert_eq!(before["change_pct"][65], json!(0.19));
        assert_eq!(before["volume_profile"]["to"], "bar-130");
        let tail = completed_overlays(
            &rows,
            &complete,
            130,
            &labels[130..],
            Tf::M1,
            "fixture",
            None,
            None,
        );
        assert_eq!(tail["ma"][0]["values"].as_array().unwrap().len(), 2);
        assert_eq!(tail["ma"][0]["last"], before["ma"][0]["last"]);
        assert!(tail["ma"][0]["values"][1].is_null());
        let unavailable = completed_overlays(
            &rows,
            &vec![false; rows.len()],
            0,
            &labels,
            Tf::M1,
            "fixture",
            None,
            None,
        );
        assert_eq!(unavailable["input_basis"]["status"], "NOT_READY");
        assert!(unavailable["blank_reason"].is_string());
        assert!(unavailable.get("ma").is_none());
    }

    fn minute(index: i64, complete: bool) -> Minute {
        Minute {
            row: row(index),
            trade_date: "2026-10-01".into(),
            quality: "HEALTHY".into(),
            session: Some("REGULAR"),
            source: Source::Live,
            basis: RowBasis::ExchangePrintsOnly,
            complete,
        }
    }

    /// A minute's basis is what `stock_data::volume_basis` states for its
    /// source — a lake row's `source_id`, a live minute's endpoint or KR
    /// division — and a source the table does not name is stated as unstated
    /// (the US day market); a five-minute bar over two bases says so.
    #[test]
    fn minute_volume_bases_are_the_stated_ones() {
        assert_eq!(
            RowBasis::of(MarketId::Us, Some("kis_overseas_minute")),
            RowBasis::ExchangePrintsOnly
        );
        assert_eq!(
            RowBasis::of(MarketId::Kr, Some("kis_domestic_minute_history")),
            RowBasis::KrxOnly
        );
        assert_eq!(
            RowBasis::of(MarketId::Us, Some("somewhere_else")),
            RowBasis::Unstated
        );
        assert_eq!(RowBasis::of(MarketId::Us, None), RowBasis::Unstated);
        assert_eq!(
            live_minute_basis(MarketId::Us, DisplaySession::Regular),
            RowBasis::ExchangePrintsOnly
        );
        assert_eq!(
            live_minute_basis(MarketId::Us, DisplaySession::After),
            RowBasis::ExchangePrintsOnly
        );
        assert_eq!(
            live_minute_basis(MarketId::Us, DisplaySession::Day),
            RowBasis::Unstated
        );
        // KR: the regular session from division J (KRX only), the extended
        // ones from UN (KRX and NXT).
        assert_eq!(
            live_minute_basis(MarketId::Kr, DisplaySession::Regular),
            RowBasis::KrxOnly
        );
        assert_eq!(
            live_minute_basis(MarketId::Kr, DisplaySession::Pre),
            RowBasis::KrxAndNxt
        );
        assert_eq!(
            live_minute_basis(MarketId::Kr, DisplaySession::After),
            RowBasis::KrxAndNxt
        );
        assert_eq!(RowBasis::ExchangePrintsOnly.code(), "EXCHANGE_PRINTS_ONLY");
        assert_eq!(
            RowBasis::ExchangePrintsOnly.text(),
            "거래소 체결만(장외 제외)"
        );
        assert_eq!(RowBasis::KrxOnly.code(), "KRX_ONLY");
        assert_eq!(RowBasis::KrxOnly.text(), "KRX 체결만(넥스트레이드 제외)");
        let mut mixed: Vec<Minute> = (0..5).map(|i| minute(i, true)).collect();
        mixed[4].basis = RowBasis::KrxAndNxt;
        assert_eq!(five_minute(mixed.into_iter())[0].basis, RowBasis::Mixed);
        assert_eq!(
            volume_bases_json([
                RowBasis::Unstated,
                RowBasis::KrxAndNxt,
                RowBasis::KrxOnly,
                RowBasis::KrxOnly
            ]),
            json!([
                {"code": "KRX_ONLY", "text": "KRX 체결만(넥스트레이드 제외)"},
                {"code": "KRX_AND_NXT", "text": "KRX·넥스트레이드 통합"},
                {"code": "UNSTATED", "text": "거래량 기준 표기 없음(이 원천의 기준이 등록되지 않음)"},
            ])
        );
    }

    /// A US minute-history row written under the old blanket `DEGRADED` is
    /// served at the quality its values give (turnover within the bar =
    /// `HEALTHY`); a row without turnover is `HEALTHY` too (its prices, lead 46
    /// 2026-10-13), one beyond the bar by more than a dollar `DEGRADED`; a KR minute-history
    /// row is re-derived too (2026-10-26: its 09:00 minute without a turnover keeps its prices),
    /// and a row of an unnamed source keeps its label.
    #[test]
    fn a_us_kis_minute_quality_is_rederived_from_its_values() {
        let mut inside = row(0);
        inside.turnover_raw = inside.close * inside.volume;
        let us = Some("kis_overseas_minute");
        assert_eq!(
            lake_minute_quality(MarketId::Us, us, "DEGRADED".into(), &inside),
            "HEALTHY"
        );
        // `kis_overseas_minute` states whole dollars: one dollar (10,000 raw at
        // scale 4) beyond the bar is tolerated, a tick more is not.
        let mut within = row(0);
        within.turnover_raw = within.high * within.volume + 10_000;
        assert_eq!(
            lake_minute_quality(MarketId::Us, us, "DEGRADED".into(), &within),
            "HEALTHY"
        );
        let mut outside = row(0);
        outside.turnover_raw = outside.high * outside.volume + 10_001;
        assert_eq!(
            lake_minute_quality(MarketId::Us, us, "HEALTHY".into(), &outside),
            "DEGRADED"
        );
        // No turnover: the traded value's gap, not the prices' (lead 46 2026-10-13).
        assert_eq!(
            lake_minute_quality(MarketId::Us, us, "DEGRADED".into(), &row(0)),
            "HEALTHY"
        );
        let kr = Some("kis_domestic_minute_history");
        assert_eq!(
            lake_minute_quality(MarketId::Kr, kr, "DEGRADED".into(), &inside),
            "HEALTHY"
        );
        assert_eq!(
            lake_minute_quality(MarketId::Kr, kr, "DEGRADED".into(), &row(0)),
            "HEALTHY"
        );
        assert_eq!(
            lake_minute_quality(MarketId::Kr, kr, "HEALTHY".into(), &outside),
            "DEGRADED"
        );
        assert_eq!(
            lake_minute_quality(MarketId::Us, None, "DEGRADED".into(), &inside),
            "DEGRADED"
        );
    }

    #[test]
    fn m5_needs_five_completed_contiguous_slots() {
        let group = |indices: &[i64], forming: Option<i64>| {
            five_minute(indices.iter().map(|i| minute(*i, forming != Some(*i))))
        };
        assert!(group(&[0, 1, 2, 3, 4], None)[0].complete);
        assert!(!group(&[0], None)[0].complete);
        assert!(!group(&[0, 1, 3, 4], None)[0].complete);
        assert!(!group(&[0, 1, 2, 3, 4], Some(3))[0].complete);
        assert!(!group(&[1, 2, 3, 4], None)[0].complete);
        let mut changed_session: Vec<Minute> = (0..5).map(|i| minute(i, true)).collect();
        changed_session[3].session = Some("AFTER");
        assert!(!five_minute(changed_session.into_iter())[0].complete);
    }

    #[test]
    fn weekly_monthly_periods_do_not_promote_current_future_or_unknown() {
        for (tf, previous, current, future) in [
            (Tf::W1, "2026-09-25", "2026-10-01", "2026-10-05"),
            (Tf::MN1, "2026-09-30", "2026-10-01", "2026-11-02"),
            // ISO-year rollover compares the ISO year, not the civil year.
            (Tf::W1, "2025-12-26", "2026-01-01", "2026-01-05"),
        ] {
            let period = period_key(current, tf).unwrap();
            assert!(period_is_completed(previous, tf, Some(&period)));
            assert!(!period_is_completed(current, tf, Some(&period)));
            assert!(!period_is_completed(future, tf, Some(&period)));
            assert!(!period_is_completed(previous, tf, None));
            assert!(!period_is_completed("invalid-date", tf, Some(&period)));
        }
    }

    fn forming_minute(
        ts_ns: i64,
        (open, high, low, close): (i64, i64, i64, i64),
        volume: i64,
        scale: u8,
        turnover: Option<i64>,
    ) -> Minute {
        Minute {
            row: Row {
                ts_ns,
                open,
                high,
                low,
                close,
                volume,
                turnover_raw: turnover.unwrap_or(NO_TURNOVER),
                available_ns: ts_ns + 1,
                revision: 0,
                scale,
                quality: 0,
                source: NO_SOURCE,
            },
            trade_date: "2026-09-29".into(),
            quality: "HEALTHY".into(),
            session: Some("REGULAR"),
            source: Source::Lake,
            basis: RowBasis::Unstated,
            complete: true,
        }
    }

    /// The forming daily bar's sum (module notes, "The forming daily bar"): every minute at
    /// the minutes' largest scale (exactly), then at the lane's when every value fits it — else
    /// kept; a minute without turnover leaves the bar without one.
    #[test]
    fn forming_minutes_sum_on_one_exact_scale() {
        // 100.0 … at one decimal, 100.50 … at two.
        let a = forming_minute(0, (1_000, 1_010, 990, 1_005), 3, 1, Some(3_015));
        let b = forming_minute(60, (10_050, 10_200, 10_000, 10_100), 4, 2, Some(40_400));
        let row = sum_minutes(&[&a, &b], 7, None).unwrap();
        assert_eq!(
            (
                row.ts_ns, row.open, row.high, row.low, row.close, row.volume, row.scale
            ),
            (7, 10_000, 10_200, 9_900, 10_100, 7, 2)
        );
        assert_eq!(row.turnover(), Some(30_150 + 40_400));
        assert_eq!(row.available_ns, 61);
        // Onto a lane at four decimals: exact.
        let lane = sum_minutes(&[&a, &b], 7, Some(4)).unwrap();
        assert_eq!(
            (lane.open, lane.close, lane.scale),
            (1_000_000, 1_010_000, 4)
        );
        assert_eq!(lane.turnover(), Some(7_055_000));
        // Onto a lane at none: the turnover 705.50 does not fit — the bar keeps two decimals.
        assert_eq!(sum_minutes(&[&a, &b], 7, Some(0)).unwrap().scale, 2);
        let c = forming_minute(120, (10_100, 10_100, 10_100, 10_100), 1, 2, None);
        assert_eq!(
            sum_minutes(&[&a, &b, &c], 7, None).unwrap().turnover(),
            None
        );
        assert!(sum_minutes(&[], 7, None).is_err());
        assert_eq!(rescale(-15, 1, 0), None);
        assert_eq!(rescale(-150, 2, 1), Some(-15));
        assert_eq!(rescale(i64::MAX, 0, 1), None);
    }

    /// A weekly / monthly bar that holds the forming daily bar is forming too.
    #[test]
    fn a_roll_up_holding_the_forming_bar_is_forming() {
        let bar = |day: &str, forming: bool| DayBar {
            day: day.to_string(),
            row: row(0),
            quality: "HEALTHY".to_string(),
            sessions: 1,
            last_day: day.to_string(),
            forming,
        };
        let rolled = roll_up(
            vec![
                bar("2026-09-25", false),
                bar("2026-09-28", false),
                bar("2026-09-29", true),
            ],
            Tf::W1,
        );
        assert_eq!(rolled.len(), 2);
        assert!(!rolled[0].forming);
        assert!(rolled[1].forming);
        assert_eq!(
            (rolled[1].sessions, rolled[1].last_day.as_str()),
            (2, "2026-09-29")
        );
    }

    /// DESK-1101-RUN P0-12: the lake writes each daily bar at the fewest decimals its values
    /// need, so a US week with a sub-cent day (or a forming bar whose minutes do not fit the
    /// lane's scale) holds bars at two scales — one weekly bar at the largest, every value
    /// lifted exactly, never a week split in two; a value that would overflow there still starts
    /// a new bar (no rounding).
    #[test]
    fn a_week_of_two_price_scales_rolls_up_into_one_bar() {
        let bar = |day: &str, (open, high, low, close): (i64, i64, i64, i64), scale: u8| DayBar {
            day: day.to_string(),
            row: Row {
                open,
                high,
                low,
                close,
                volume: 100,
                turnover_raw: close * 100,
                scale,
                ..row(0)
            },
            quality: "HEALTHY".to_string(),
            sessions: 1,
            last_day: day.to_string(),
            forming: false,
        };
        // Mon $12.34 … at two decimals, Tue a $12.3456 print at four, Wed back at two.
        let rolled = roll_up(
            vec![
                bar("2026-09-28", (1_234, 1_250, 1_220, 1_240), 2),
                bar("2026-09-29", (124_000, 126_000, 123_456, 125_000), 4),
                bar("2026-09-30", (1_250, 1_270, 1_245, 1_260), 2),
            ],
            Tf::W1,
        );
        assert_eq!(rolled.len(), 1, "one ISO week, one bar");
        let week = &rolled[0].row;
        assert_eq!(
            (week.open, week.high, week.low, week.close, week.scale),
            (123_400, 127_000, 122_000, 126_000, 4)
        );
        assert_eq!(week.volume, 300);
        assert_eq!(week.turnover(), Some(12_400_000 + 12_500_000 + 12_600_000));
        assert_eq!(
            (rolled[0].sessions, rolled[0].last_day.as_str()),
            (3, "2026-09-30")
        );
        // A month the same way (MN1).
        assert_eq!(
            roll_up(
                vec![
                    bar("2026-09-28", (1_234, 1_250, 1_220, 1_240), 2),
                    bar("2026-09-29", (124_000, 126_000, 123_456, 125_000), 4),
                ],
                Tf::MN1
            )
            .len(),
            1
        );
        // A value that does not fit the larger scale: kept apart, not rounded.
        let huge = roll_up(
            vec![
                bar("2026-09-28", (i64::MAX / 10, i64::MAX / 10, 1, 1), 0),
                bar("2026-09-29", (1, 1, 1, 1), 4),
            ],
            Tf::W1,
        );
        assert_eq!(huge.len(), 2);
        assert_eq!(huge[0].row.scale, 0);
    }

    /// The forming bar is on the daily view's basis only when the view could be read: an
    /// `UNREADABLE` basis refuses it with its cause as a closed-code reason; the stored rows
    /// (`RAW_NO_ACTION`) take it.
    #[test]
    fn forming_session_refuses_an_unreadable_basis() {
        let basis = |code: &'static str| ChartBasis {
            code,
            blank_reason: Some("기업행위 원장을 읽을 수 없음".to_string()),
            cause: None,
            as_of_ns: 0,
            view: None,
            days: Vec::new(),
            cuts_blank_reason: None,
            marks: Vec::new(),
            bar_basis: Vec::new(),
            raw_multipliers: None,
        };
        let (code, why) =
            intraday_basis::forming_session(&basis(BASIS_UNREADABLE), 20_000).unwrap_err();
        assert_eq!(code, "UNREADABLE");
        assert_eq!(why["code"], "UNJUDGEABLE");
        assert_eq!(why["text"], "기업행위 원장을 읽을 수 없음");
        assert!(intraday_basis::forming_session(&basis(RAW_NO_ACTION), 20_000).is_ok());
    }
}

#[cfg(test)]
mod break_mark_tests {
    use super::*;
    use stock_analysis::price_basis::{Ledger, VerdictEvidence};
    use stock_data::adjust::{AsOf, BreakVerdict, ReplayMode};

    const DAY_NS: i64 = 86_400_000_000_000;

    /// Four US sessions: 100.00, 101.00, 45.00 (a -55 % day), 46.00.
    fn lane() -> (Vec<SeriesBar>, Vec<i32>) {
        let days = vec![20_605, 20_606, 20_607, 20_608];
        let bars = days
            .iter()
            .zip([10_000i64, 10_100, 4_500, 4_600])
            .map(|(day, close)| {
                let p = |raw| Price::new(raw, 2).expect("price");
                SeriesBar {
                    date: *day,
                    bar: Bar::new(
                        i64::from(*day) * DAY_NS,
                        p(close),
                        p(close + 10),
                        p(close - 10),
                        p(close),
                        1_000,
                    )
                    .expect("bar"),
                    basis: BarBasis::Raw,
                }
            })
            .collect();
        (bars, days)
    }

    fn view_of(verdicts: &[BreakVerdict], at_ns: i64) -> AdjustedSeries {
        let (bars, days) = lane();
        adjust_series(
            "US-000000123",
            stock_domain::market::MarketId::Us,
            &bars,
            &[],
            verdicts,
            &AsOf {
                at_ns,
                market_date: 30_000,
                mode: ReplayMode::IdealPit,
            },
            &days,
            &PricePolicy::back_adjusted(),
            &ResolveConfig::default(),
        )
        .expect("view")
    }

    #[test]
    fn a_pending_break_and_a_checked_one_are_marked_with_their_evidence() {
        let (_, days) = lane();
        let checked = 30 * DAY_NS + 21_000 * DAY_NS;
        let verdict = BreakVerdict {
            verdict_id: "US:US-000000123:2026-06-03:r0".to_string(),
            instrument_id: "US-000000123".to_string(),
            ticker: "ABVX".to_string(),
            session_date: 20_607,
            kind: BreakVerdictKind::RealMove,
            available_at_ns: checked,
            ingested_at_ns: checked,
            revision: 0,
        };
        let ledger = Ledger::from_parts(
            Vec::new(),
            vec![("ABVX".to_string(), "US-000000123".to_string(), 0, None)],
        )
        .with_verdicts(vec![verdict.clone()])
        .with_evidence([(
            verdict.verdict_id.clone(),
            VerdictEvidence {
                ticker: "ABVX".to_string(),
                id_resolved_at: "CHECK".to_string(),
                evidence_url: "https://example.com/abvx".to_string(),
                evidence_kind: "news".to_string(),
                evidence_summary: "trial result".to_string(),
                confidence: "HIGH".to_string(),
                checker: "fixture".to_string(),
                checked_at_ns: checked,
            },
        )]);

        let pending = break_marks(
            &view_of(std::slice::from_ref(&verdict), checked - 1),
            &days,
            &ledger,
        );
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].0, 20_607);
        assert_eq!(pending[0].1["status"], "PENDING_VERIFICATION");
        assert_eq!(pending[0].1["trade_date"], "2026-06-03");
        assert_eq!(pending[0].1["close_ratio"], 0.4455);
        assert!(pending[0].1["verdict"].is_null());

        let checked_view = view_of(&[verdict], checked);
        assert!(checked_view.cuts.is_empty());
        let marks = break_marks(&checked_view, &days, &ledger);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].1["status"], "VERIFIED_REAL_MOVE");
        assert_eq!(marks[0].1["verdict"]["verdict"], "REAL_MOVE");
        assert_eq!(
            marks[0].1["verdict"]["evidence_url"],
            "https://example.com/abvx"
        );
        assert_eq!(marks[0].1["verdict"]["evidence_summary"], "trial result");
    }
}
