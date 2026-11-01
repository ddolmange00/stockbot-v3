//! `ui.market_context.v1` — market-scope features from the lake (`plan/DAT.md` DAT-22):
//! the latest value of every `MKT:KR` / `MKT:US` feature (except the families no screen
//! reads, counted in `latest_omitted` — `LATEST_OMITTED`) with its own clocks and an
//! age verdict, plus a series for the daily gauges (VKOSPI, KOSPI, KOSDAQ, the KOSPI
//! fear-greed index, the KRX close counts of KOSPI advancers and decliners
//! and of its 52-week highs and lows) with two display statistics (change from the
//! previous point, percentile rank within the window). A count (`QTY`) is served as
//! its number (`value_raw` over `10^value_scale`), the way the latest entry states it.
//!
//! The rows are the ones the collector jobs commit to
//! `data/lake/features/features/market=<M>/scope=MARKET/period=<YYYY-MM>`
//! (`stock_domain::lake::market_features_partition`), read with sha256
//! verification through `stock_lake::read_partition`. Every tick reads each
//! month's `CURRENT` (a few bytes) for the current UTC month and the twelve
//! before it, and reads a partition again only when its generation moved; the
//! latest value per feature, the series and the collector's closed days are
//! rebuilt only then too, so a tick only judges age against the clock. When a
//! feature was restated under a higher `feature_version` (a changed method — the
//! lake keeps both), the higher version wins at the same instant, in the latest
//! value and in the series — a restated instant without a value leaves no point
//! rather than letting the older value show through. A
//! quarantined file is not skipped silently: the market's source entry turns
//! `UNREADABLE` and says why.
//!
//! The age verdict is this reader's (the producer states quality, the reader judges
//! age — `stock_domain::feature_rows`), from the row's own `ts_ns`, the moment the
//! value describes, and every entry names its rule (`stale_rule`): the US values
//! are stale after 36 hours (`age`, `stale_after_minutes` = 2160). KR values
//! follow the KRX sessions (`stock_data::calendar::session` boundaries) and carry no
//! minutes — a pre-open expectation stands until the session opens on its own day
//! (`kr_preopen`), and a session day is a weekday the
//! collector did not judge closed (`kr_mkt_open_day` = 0, the KIS holiday lookup); a
//! weekday it never judged counts as a session day, so a dead collector still reads
//! as stale:
//!
//! * values that only move in the session (`kr_session`) — market breadth (the KIS board
//!   counts), the intraday prints
//!   (`*_last`), the real-time KOSPI fear-greed index and its components — are 15
//!   minutes old at most during the session (09:00–15:40 KST). Outside it the latest
//!   value must be the close of the last session that ended (collected at 15:30 or
//!   later that day): then it is not stale but `market_closed`, which the desk labels
//!   as the close;
//! * daily closes (`kr_daily` — VKOSPI, KOSPI, KOSDAQ, their day changes, the bond
//!   ETF, the KRX option volumes and put/call, the KRX close counts of advancers and
//!   decliners (`kr_breadth_*_close`), the KIS bond rates, the daily fear-greed index)
//!   are written the next morning, so the close
//!   expected by now is the last session before today (before 08:00 KST, the one
//!   before that); an older one is stale.
//!
//! The market's `health` counts the values that should be current: the pre-open
//! expectations (bound to their window), the collector's day verdicts and the
//! optional per-day fear-greed components are left out of it.
//!
//! The same reader also keeps the last two daily closes of VIX and USD/KRW (`STRIP_DAILY`) for
//! the index strip (`ui.index_strip.v1`, [`LakeFeatures::daily_closes`]) and the last
//! [`MACRO_POINTS`] points of the macro panel's features (`MACRO_SERIES`, `ui.macro_panel.v1`,
//! [`LakeFeatures::macro_points`] — DESK-1018 C5); they are not part of this model's response.
//! The panel judges a value's age with this reader's rule ([`LakeFeatures::daily_age`]), so the
//! two models cannot disagree about one value. The publishers of the Fed H.10 and EIA series
//! (`us_macro_*`, `stock-filings public-macro`) post them once a week with a value per day, so
//! they follow their own rule (`us_weekly`): stale when the newest value describes a day more
//! than twelve days ago (a week's release plus the days it covers and a holiday).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, FixedOffset, Months, NaiveDate, TimeZone, Timelike, Utc};
use serde_json::{Map, Value, json};
use stock_data::calendar::session::{
    KR_CONTINUOUS_OPEN, KR_MANAGE_SESSION_END, KR_SESSION_COMPLETE,
};
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{FEATURES_DATASET, LAKE_FEATURES, market_features_segment};
use stock_domain::market::MarketId;
use stock_lake::{Verify, layout, read_partition};

use super::blank;
use super::envelope::SourceFile;
use super::models::ModelOutput;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// `ui.market_context.v1`.
pub const MARKET_CONTEXT: &str = "ui.market_context.v1";
/// Months of partitions read: the current UTC month and the twelve before it.
const MONTHS: u32 = 13;
/// Points kept per series (about a year of sessions).
const SERIES_POINTS: usize = 260;
/// Features that carry a series.
const SERIES_FEATURES: [&str; 8] = [
    "kr_mkt_vkospi",
    "kr_mkt_kospi",
    "kr_mkt_kosdaq",
    "kr_mkt_fear_greed_kospi_daily",
    "kr_breadth_kospi_adv_close",
    "kr_breadth_kospi_dec_close",
    "kr_breadth_kospi_high52w_close",
    "kr_breadth_kospi_low52w_close",
];
/// Daily closes the index strip reads ([`LakeFeatures::daily_closes`]): VIX (`overseas_index`
/// `N`/`VIX`) and USD/KRW (`fx_daily` `X`/`FX@KRW`), both KIS `FHKST03030100` through
/// `kis_observe`. Kept apart from [`SERIES_FEATURES`] so `ui.market_context.v1` does not change.
const STRIP_DAILY: [&str; 2] = ["us_idx_vix_ovrs_nmix_prpr", "kr_fx_fx_krw_ovrs_nmix_prpr"];
/// Points kept per macro-panel feature: twenty sessions of mini line and the one before them
/// (the first point's change).
pub const MACRO_POINTS: usize = 21;
/// The macro panel's features (`ui.macro_panel.v1`, DESK-1018 C5) whose last [`MACRO_POINTS`]
/// points this reader keeps — the ids the collectors write (ECOS `ecos_rates.py`, KIS
/// `kis_observe.py`, KRX `krx_market_context.py`, `stock-filings treasury-yields` /
/// `public-macro`). `kr_mkt_vkospi` already has a [`SERIES_FEATURES`] series and is read from it.
pub const MACRO_SERIES: [&str; 29] = [
    "kr_rate_ktb_3y",
    "kr_rate_ktb_10y",
    "kr_rate_corp_aa_3y",
    "kr_rate_corp_bbb_3y",
    "kr_fx_fx_krw_ovrs_nmix_prpr",
    "kr_opt_k200_put_call",
    "us_idx_vix_ovrs_nmix_prpr",
    "us_rate_ust_1m",
    "us_rate_ust_2m",
    "us_rate_ust_3m",
    "us_rate_ust_4m",
    "us_rate_ust_6m",
    "us_rate_ust_1y",
    "us_rate_ust_2y",
    "us_rate_ust_3y",
    "us_rate_ust_5y",
    "us_rate_ust_7y",
    "us_rate_ust_10y",
    "us_rate_ust_20y",
    "us_rate_ust_30y",
    "us_macro_usd_broad",
    "us_macro_usd_afe",
    "us_macro_usd_eme",
    "us_macro_fx_eur",
    "us_macro_fx_jpy",
    "us_macro_fx_cny",
    "us_macro_fx_krw",
    "us_macro_wti",
    "us_macro_brent",
];
/// The market-direction model's features (`ui.market_direction.v1`) that need about a year of
/// points beyond [`SERIES_FEATURES`] (VKOSPI and the KRX close counts of advancers and decliners
/// are read from there): the K200 option put/call of volume (KRX), VIX (KIS), the Fed H.10 broad
/// dollar and the 10-year Treasury yield. [`SERIES_POINTS`] kept each
/// ([`LakeFeatures::direction_points`]); not part of this model's response.
pub const DIRECTION_SERIES: [&str; 4] = [
    "kr_opt_k200_put_call",
    "us_idx_vix_ovrs_nmix_prpr",
    "us_macro_usd_broad",
    "us_rate_ust_10y",
];
/// The weekly-published US families (Fed H.10, EIA spot — `stock-filings public-macro`): one
/// value per day, posted once a week.
const US_WEEKLY_PREFIX: &str = "us_macro_";
/// Age rule of [`US_WEEKLY_PREFIX`]: twelve days from the day the value describes (a week's
/// release, the days it covers, a holiday that moves the release a day — `[U]`).
const US_WEEKLY_RULE_NS: i64 = 12 * 24 * 60 * NS_PER_MINUTE;
const NS_PER_MINUTE: i64 = 60_000_000_000;
/// Feature families the lake keeps under `MKT:<M>` that no screen reads, left out of
/// `latest` (`prefix`, why, whether the rows still count in the market's `health` and
/// `as_of`); the response says how many were left out and why. The CFTC
/// commitments-of-traders positions (`cot_*`, ~4,300 US rows) were 90% of the
/// response (1.4 MB against the 1 MB single-response budget, `plan/UI.md` §11) — delivery
/// only, they still count. The Cboe rows (`cboe_*`, `open_data us_cboe`) are retired: Cboe's
/// terms forbid storing its data in a retrieval system (f1 2026-10-18,
/// `docs/research/2026-10-18-free-source-terms.md`), VIX moves to KIS (`us_idx_vix_*`), and
/// the rows kept until the owner decides on them are not read — nor counted, or a stopped
/// collector would leave the US health PARTIAL for good. The CNN Fear & Greed rows
/// (`us_mkt_fear_greed_cnn` and its seven components) are retired the same way: CNN's terms
/// (<https://www.cnn.com/terms> §3) allow downloads "for your personal use only" with "no
/// copying" of downloaded material, which does not explicitly permit our automated use (lead
/// 2026-10-18, `docs/research/2026-10-18-source-terms-addendum.md` C5); the collector is gone and
/// the stored rows stay until the owner decides on them.
pub(crate) const LATEST_OMITTED: [(&str, &str, bool); 3] = [
    (
        "cot_",
        "CFTC 미결제 포지션(주간) — 화면 소비자 없음, 응답 크기 예산 때문에 latest 에서 뺌 · health·as_of 계산에는 그대로 들어감",
        true,
    ),
    (
        "cboe_",
        "Cboe 지수·풋콜 — 약관이 저장을 금지해 수집을 멈춤(VIX 는 KIS 해외지수로), 남은 행은 삭제 결정 전 보관만 · health·as_of 에 넣지 않음",
        false,
    ),
    (
        "us_mkt_fear_greed_cnn",
        "CNN 공포·탐욕 — 약관(개인 용도만 · 복제 금지)이 자동 이용을 허락하지 않아 수집을 멈춤(2026-10-18), 남은 행은 삭제 결정 전 보관만 · health·as_of 에 넣지 않음",
        false,
    ),
];
/// The collector's trading-day verdict for the KST date of its `ts_ns` (1 open, 0 closed).
const KR_OPEN_DAY: &str = "kr_mkt_open_day";
/// KRX regular session in KST minutes of the day: continuous matching opens to the
/// end of the manage window (the closing single-price auction and hand-off).
const KR_SESSION: std::ops::Range<u32> = KR_CONTINUOUS_OPEN.minutes_since_midnight() as u32
    ..KR_MANAGE_SESSION_END.minutes_since_midnight() as u32;
/// A session-bound value collected once the day's bar is final is that session's close.
const KR_CLOSE_FROM: u32 = KR_SESSION_COMPLETE.minutes_since_midnight() as u32;
/// Age rule for the values that follow no session (the US values).
const AGE_RULE_NS: i64 = 36 * 60 * NS_PER_MINUTE;
/// The daily job writes the previous session's close by this KST minute (07:30 run).
const KR_DAILY_READY: u32 = 8 * 60;

/// KR values that move only while the KRX session is open.
fn kr_session_bound(feature_id: &str) -> bool {
    (feature_id.starts_with("kr_breadth_") && !kr_close_count(feature_id))
        || (feature_id.starts_with("kr_mkt_")
            && (feature_id.ends_with("_last") || feature_id.ends_with("_last_change_pct")))
        || (feature_id.starts_with("kr_mkt_fear_greed_kospi")
            && !feature_id.starts_with("kr_mkt_fear_greed_kospi_daily"))
}

/// The KRX close counts of advancers and decliners (a daily value, not the board).
fn kr_close_count(feature_id: &str) -> bool {
    feature_id.starts_with("kr_breadth_") && feature_id.ends_with("_close")
}

/// KR daily closes: the value is that session's close, `ts_ns` its open label.
fn kr_daily(feature_id: &str) -> bool {
    matches!(
        feature_id,
        "kr_mkt_vkospi"
            | "kr_mkt_kospi"
            | "kr_mkt_kosdaq"
            | "kr_mkt_vkospi_change_pct"
            | "kr_mkt_kospi_change_pct"
            | "kr_mkt_kosdaq_change_pct"
            | "kr_mkt_ktb10y_etf"
    ) || feature_id.starts_with("kr_mkt_fear_greed_kospi_daily")
        || feature_id.starts_with("kr_opt_")
        || feature_id.starts_with("kr_rate_")
        || kr_close_count(feature_id)
}

/// Values that count toward the market's `health`: not the pre-open expectations
/// (bound to their window), not the day verdicts, not the optional per-day
/// fear-greed components.
fn counts_for_health(feature_id: &str) -> bool {
    !(feature_id.starts_with("kr_preopen_")
        || feature_id == KR_OPEN_DAY
        || feature_id.starts_with("kr_mkt_fear_greed_kospi_daily_"))
}

/// `(stale, market_closed, rule, minutes)` for one latest value.
fn age_verdict(
    market: MarketId,
    feature_id: &str,
    ts_ns: i64,
    now_ns: i64,
    closed: &BTreeSet<NaiveDate>,
) -> (bool, bool, &'static str, Option<i64>) {
    if market == MarketId::Kr {
        if kr_session_bound(feature_id) {
            let (stale, market_closed) = kr_session_age(ts_ns, now_ns, closed);
            return (stale, market_closed, "kr_session", None);
        }
        if kr_daily(feature_id) {
            return (
                kr_daily_stale(ts_ns, now_ns, closed),
                false,
                "kr_daily",
                None,
            );
        }
        if feature_id.starts_with("kr_preopen_") {
            return (kr_preopen_stale(ts_ns, now_ns), false, "kr_preopen", None);
        }
    }
    if market == MarketId::Us && feature_id.starts_with(US_WEEKLY_PREFIX) {
        return (
            now_ns.saturating_sub(ts_ns) > US_WEEKLY_RULE_NS,
            false,
            "us_weekly",
            Some(US_WEEKLY_RULE_NS / NS_PER_MINUTE),
        );
    }
    (
        now_ns.saturating_sub(ts_ns) > AGE_RULE_NS,
        false,
        "age",
        Some(AGE_RULE_NS / NS_PER_MINUTE),
    )
}

fn kst(ns: i64) -> DateTime<FixedOffset> {
    let offset = FixedOffset::east_opt(9 * 3600).expect("+09:00 is a valid offset");
    Utc.timestamp_nanos(ns).with_timezone(&offset)
}

fn kst_minute(at: &DateTime<FixedOffset>) -> u32 {
    at.hour() * 60 + at.minute()
}

/// A weekday the collector did not judge closed.
fn kr_session_day(day: NaiveDate, closed: &BTreeSet<NaiveDate>) -> bool {
    day.weekday().number_from_monday() <= 5 && !closed.contains(&day)
}

/// The last session day strictly before `day` (a month of closed days at most —
/// past that the day itself comes back, which reads everything as stale).
fn kr_previous_session(day: NaiveDate, closed: &BTreeSet<NaiveDate>) -> NaiveDate {
    let mut at = day;
    for _ in 0..31 {
        match at.pred_opt() {
            Some(previous) => at = previous,
            None => return day,
        }
        if kr_session_day(at, closed) {
            return at;
        }
    }
    day
}

/// `(stale, market_closed)` for a session-bound KR value. `closed` = the KST dates
/// the collector judged closed.
fn kr_session_age(ts_ns: i64, now_ns: i64, closed: &BTreeSet<NaiveDate>) -> (bool, bool) {
    let now = kst(now_ns);
    let today = now.date_naive();
    let minute = kst_minute(&now);
    let open_today = kr_session_day(today, closed);
    if open_today && KR_SESSION.contains(&minute) {
        return (now_ns.saturating_sub(ts_ns) > 15 * NS_PER_MINUTE, false);
    }
    let last = if open_today && minute >= KR_SESSION.end {
        today
    } else {
        kr_previous_session(today, closed)
    };
    let at = kst(ts_ns);
    let close = at.date_naive() == last && kst_minute(&at) >= KR_CLOSE_FROM;
    (!close, close)
}

/// A pre-open expectation stands until the session opens on its own day.
fn kr_preopen_stale(ts_ns: i64, now_ns: i64) -> bool {
    let (at, now) = (kst(ts_ns), kst(now_ns));
    now.date_naive() > at.date_naive() || kst_minute(&now) >= KR_SESSION.start
}

/// A KR daily close older than the session expected by now.
fn kr_daily_stale(ts_ns: i64, now_ns: i64, closed: &BTreeSet<NaiveDate>) -> bool {
    let now = kst(now_ns);
    let mut expected = kr_previous_session(now.date_naive(), closed);
    if kst_minute(&now) < KR_DAILY_READY {
        expected = kr_previous_session(expected, closed);
    }
    kst(ts_ns).date_naive() < expected
}

/// One committed row, owned (the Arrow batches are dropped after the read).
#[derive(Clone, Debug)]
struct Row {
    feature_id: String,
    /// `major.minor.patch` of the method that produced the value.
    version: (u32, u32, u32),
    ts_ns: i64,
    value_kind: String,
    value: Option<f64>,
    value_raw: Option<i64>,
    value_scale: Option<u8>,
    sample_n: Option<i32>,
    available_at_ns: i64,
    quality: String,
}

impl Row {
    /// The row's number: `value`, or a scaled integer (`value_raw` over
    /// `10^value_scale` — the counts are scale 0, so exact).
    fn number(&self) -> Option<f64> {
        self.value.or_else(|| {
            let raw = self.value_raw?;
            let scale = i32::from(self.value_scale.unwrap_or(0));
            // Counts and prices well inside f64's exact integer range.
            #[allow(clippy::cast_precision_loss)]
            let raw = raw as f64;
            Some(raw / 10f64.powi(scale))
        })
    }
}

/// One daily close of a market feature: `ts_ns` is that session's open label (`kis_observe` —
/// the trade date is its market-local date), `value` the row's number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DailyPoint {
    /// The session's open label, ns since the Unix epoch.
    pub ts_ns: i64,
    /// The close.
    pub value: f64,
}

/// One served point of a macro-panel feature ([`LakeFeatures::macro_points`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacroPoint {
    /// The instant the value describes (the collector's daily label), ns since the Unix epoch.
    pub ts_ns: i64,
    /// The row's number.
    pub value: f64,
    /// When the value was received, ns since the Unix epoch.
    pub available_at_ns: i64,
}

/// The latest row of a feature ([`LakeFeatures::latest_fact`]).
#[derive(Clone, Debug, PartialEq)]
pub struct LatestFact {
    /// The instant the value describes, ns.
    pub ts_ns: i64,
    /// The row's number; `None` for a row the collector wrote without a value.
    pub value: Option<f64>,
    /// When the row was received, ns.
    pub available_at_ns: i64,
    /// The producer's quality (`HEALTHY`, `MISSING`, …).
    pub quality: String,
}

/// The served points of each feature: one per instant — the highest version, then its earliest
/// receipt — and none when that one has no value (an older version does not show through);
/// oldest first, the last `keep`.
fn served(
    features: BTreeMap<&'static str, Vec<&Row>>,
    keep: usize,
) -> BTreeMap<&'static str, Vec<Row>> {
    features
        .into_iter()
        .map(|(name, mut points)| {
            points.sort_by_key(|row| (row.ts_ns, Reverse(row.version), row.available_at_ns));
            points.dedup_by_key(|row| row.ts_ns);
            points.retain(|row| row.number().is_some());
            let start = points.len().saturating_sub(keep);
            (
                name,
                points[start..].iter().map(|row| (*row).clone()).collect(),
            )
        })
        .collect()
}

/// A partition's rows at the generation they were read at.
#[derive(Debug)]
struct Cached {
    generation: u64,
    rows: Vec<Row>,
}

/// What one market's partitions gave, kept between ticks. `latest`, `series` and
/// `closed` are rebuilt only when `built_from` (the partitions and generations
/// read) moved.
#[derive(Debug, Default)]
struct MarketRead {
    built_from: Vec<(String, u64)>,
    /// Latest row per feature: the newest instant, then the earliest receipt of it.
    latest: BTreeMap<String, Row>,
    /// The served points of each series feature, oldest first, one per instant.
    series: BTreeMap<&'static str, Vec<Row>>,
    /// The last two points of each [`STRIP_DAILY`] feature, by the series rule, oldest first.
    daily: BTreeMap<&'static str, Vec<Row>>,
    /// The last [`MACRO_POINTS`] points of each [`MACRO_SERIES`] feature, by the series rule,
    /// oldest first.
    macro_series: BTreeMap<&'static str, Vec<Row>>,
    /// The last [`SERIES_POINTS`] points of each [`DIRECTION_SERIES`] feature, by the series
    /// rule, oldest first.
    direction_series: BTreeMap<&'static str, Vec<Row>>,
    /// KST dates the collector judged closed (`kr_mkt_open_day` = 0).
    closed: BTreeSet<NaiveDate>,
    partitions: usize,
    problems: Vec<String>,
}

impl MarketRead {
    fn rebuild<'a>(&mut self, rows: impl Iterator<Item = &'a Row>) {
        let mut latest: BTreeMap<&str, &Row> = BTreeMap::new();
        let mut series: BTreeMap<&'static str, Vec<&Row>> = BTreeMap::new();
        let mut daily: BTreeMap<&'static str, Vec<&Row>> = BTreeMap::new();
        let mut macro_series: BTreeMap<&'static str, Vec<&Row>> = BTreeMap::new();
        let mut direction_series: BTreeMap<&'static str, Vec<&Row>> = BTreeMap::new();
        let mut closed = BTreeSet::new();
        for row in rows {
            let slot = latest.entry(row.feature_id.as_str()).or_insert(row);
            if (row.ts_ns, row.version, -row.available_at_ns)
                > (slot.ts_ns, slot.version, -slot.available_at_ns)
            {
                *slot = row;
            }
            if let Some(&name) = SERIES_FEATURES.iter().find(|&&name| name == row.feature_id) {
                series.entry(name).or_default().push(row);
            }
            if let Some(&name) = STRIP_DAILY.iter().find(|&&name| name == row.feature_id) {
                daily.entry(name).or_default().push(row);
            }
            if let Some(&name) = MACRO_SERIES.iter().find(|&&name| name == row.feature_id) {
                macro_series.entry(name).or_default().push(row);
            }
            if let Some(&name) = DIRECTION_SERIES
                .iter()
                .find(|&&name| name == row.feature_id)
            {
                direction_series.entry(name).or_default().push(row);
            }
            if row.feature_id == KR_OPEN_DAY && row.value_raw == Some(0) {
                closed.insert(kst(row.ts_ns).date_naive());
            }
        }
        self.latest = latest
            .into_iter()
            .map(|(id, row)| (id.to_string(), row.clone()))
            .collect();
        self.series = served(series, SERIES_POINTS);
        self.daily = served(daily, 2);
        self.macro_series = served(macro_series, MACRO_POINTS);
        self.direction_series = served(direction_series, SERIES_POINTS);
        self.closed = closed;
    }
}

/// The lake reader the materializer keeps between ticks.
#[derive(Debug)]
pub struct LakeFeatures {
    root: PathBuf,
    cache: HashMap<String, Cached>,
    markets: BTreeMap<&'static str, MarketRead>,
}

impl LakeFeatures {
    /// A reader over `<repo_root>/data/lake/features`. Nothing is read until
    /// [`LakeFeatures::refresh`].
    pub fn new(repo_root: &Path) -> LakeFeatures {
        LakeFeatures {
            root: repo_root.join("data").join(LAKE_FEATURES),
            cache: HashMap::new(),
            markets: BTreeMap::new(),
        }
    }

    /// Re-reads the partitions whose generation moved since the last refresh.
    pub fn refresh(&mut self, now_us: i64) {
        let months = month_labels(now_us);
        let mut seen = Vec::new();
        for market in [MarketId::Kr, MarketId::Us] {
            let mut problems = Vec::new();
            let mut partitions = 0usize;
            let mut current: Vec<(String, u64)> = Vec::new();
            for month in &months {
                let partition = market_features_segment(market, month);
                let dir = match layout::partition_dir(&self.root, FEATURES_DATASET, &partition) {
                    Ok(dir) => dir,
                    Err(err) => {
                        problems.push(format!("{partition}: {err}"));
                        continue;
                    }
                };
                let generation = match layout::read_current(&dir) {
                    Ok(None) => continue,
                    Ok(Some(generation)) => generation,
                    Err(err) => {
                        problems.push(format!("{partition}: CURRENT {err}"));
                        continue;
                    }
                };
                seen.push(partition.clone());
                partitions += 1;
                let fresh = self
                    .cache
                    .get(&partition)
                    .is_some_and(|cached| cached.generation == generation);
                if !fresh {
                    match load(&self.root, &partition) {
                        Ok((generation, rows)) => {
                            self.cache
                                .insert(partition.clone(), Cached { generation, rows });
                        }
                        Err(problem) => {
                            self.cache.remove(&partition);
                            problems.push(format!("{partition}: {problem}"));
                            continue;
                        }
                    }
                }
                if let Some(cached) = self.cache.get(&partition) {
                    current.push((partition, cached.generation));
                }
            }
            let cache = &self.cache;
            let read = self.markets.entry(market.code()).or_default();
            if read.built_from != current {
                read.rebuild(
                    current
                        .iter()
                        .filter_map(|(partition, _)| cache.get(partition))
                        .flat_map(|cached| cached.rows.iter()),
                );
                read.built_from = current;
            }
            read.partitions = partitions;
            read.problems = problems;
        }
        self.cache.retain(|partition, _| seen.contains(partition));
    }

    /// The latest daily close of a `STRIP_DAILY` feature of `market` and the one before it, by
    /// the series rule (one point per instant, the highest version then its earliest receipt, a
    /// value present); `None` when the lake holds no such point (why:
    /// [`LakeFeatures::market_blank`], else the feature was never written).
    pub fn daily_closes(
        &self,
        market: MarketId,
        feature_id: &str,
    ) -> Option<(DailyPoint, Option<DailyPoint>)> {
        let points = self.markets.get(market.code())?.daily.get(feature_id)?;
        let point = |row: &Row| {
            row.number().map(|value| DailyPoint {
                ts_ns: row.ts_ns,
                value,
            })
        };
        let (last, before) = points.split_last()?;
        Some((point(last)?, before.last().and_then(point)))
    }

    /// Whether a [`LakeFeatures::daily_closes`] point at `ts_ns` is stale at `now_ns` by the rule
    /// `ui.market_context.v1` gives the same feature (`age_verdict`, with the KST dates the
    /// collector judged closed): `(stale, stale_rule, stale_after_minutes)` — the strip's daily
    /// closes and the market page cannot disagree about one value.
    pub fn daily_age(
        &self,
        market: MarketId,
        feature_id: &str,
        ts_ns: i64,
        now_ns: i64,
    ) -> (bool, &'static str, Option<i64>) {
        let empty = BTreeSet::new();
        let closed = self
            .markets
            .get(market.code())
            .map_or(&empty, |read| &read.closed);
        let (stale, _, rule, minutes) = age_verdict(market, feature_id, ts_ns, now_ns, closed);
        (stale, rule, minutes)
    }

    /// The last [`MACRO_POINTS`] served points of a [`MACRO_SERIES`] feature of `market` (or of a
    /// [`SERIES_FEATURES`] one, its tail), oldest first, by the series rule; empty when the lake
    /// holds none.
    pub fn macro_points(&self, market: MarketId, feature_id: &str) -> Vec<MacroPoint> {
        let Some(read) = self.markets.get(market.code()) else {
            return Vec::new();
        };
        let Some(points) = read
            .macro_series
            .get(feature_id)
            .or_else(|| read.series.get(feature_id))
        else {
            return Vec::new();
        };
        let start = points.len().saturating_sub(MACRO_POINTS);
        points[start..]
            .iter()
            .filter_map(|row| {
                row.number().map(|value| MacroPoint {
                    ts_ns: row.ts_ns,
                    value,
                    available_at_ns: row.available_at_ns,
                })
            })
            .collect()
    }

    /// Every kept served point of a [`DIRECTION_SERIES`] or [`SERIES_FEATURES`] feature of
    /// `market` (at most [`SERIES_POINTS`]), oldest first, by the series rule; empty when the lake
    /// holds none (`ui.market_direction.v1`).
    pub fn direction_points(&self, market: MarketId, feature_id: &str) -> Vec<MacroPoint> {
        let Some(read) = self.markets.get(market.code()) else {
            return Vec::new();
        };
        read.direction_series
            .get(feature_id)
            .or_else(|| read.series.get(feature_id))
            .map(|points| {
                points
                    .iter()
                    .filter_map(|row| {
                        row.number().map(|value| MacroPoint {
                            ts_ns: row.ts_ns,
                            value,
                            available_at_ns: row.available_at_ns,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The latest row of `feature_id` in `market` as `ui.market_context.v1`'s `latest` holds it
    /// (the newest instant, the highest version, its earliest receipt) — a row the collector wrote
    /// without a value too; `None` when the lake holds no row of it.
    pub fn latest_fact(&self, market: MarketId, feature_id: &str) -> Option<LatestFact> {
        let row = self.markets.get(market.code())?.latest.get(feature_id)?;
        Some(LatestFact {
            ts_ns: row.ts_ns,
            value: row.number(),
            available_at_ns: row.available_at_ns,
            quality: row.quality.clone(),
        })
    }

    /// Why `market` has nothing to read: a partition this reader could not read, or no partition
    /// at all (never written, or not refreshed yet); `None` once some partition was read cleanly.
    pub fn market_blank(&self, market: MarketId) -> Option<String> {
        let empty = MarketRead::default();
        let read = self.markets.get(market.code()).unwrap_or(&empty);
        // Screen words: the market, not the store's partition or the job's name.
        let word = match market {
            MarketId::Kr => "국장",
            MarketId::Us => "미장",
        };
        if !read.problems.is_empty() {
            Some(format!(
                "{word} 시장 지표 기록을 읽지 못함 — {}",
                read.problems.join(" · ")
            ))
        } else if read.partitions == 0 {
            Some(format!(
                "{word} 시장 지표가 아직 수집되지 않음 — 수집 작업이 아직 기록을 남기지 않음"
            ))
        } else {
            None
        }
    }

    /// `market`'s `source.files` entry, as `ui.market_context.v1` lists it.
    pub fn lake_file(&self, market: MarketId) -> SourceFile {
        let empty = MarketRead::default();
        source_file(market, self.markets.get(market.code()).unwrap_or(&empty))
    }
}

/// `YYYY-MM` for the current UTC month and the twelve before it, newest first.
fn month_labels(now_us: i64) -> Vec<String> {
    let now = Utc
        .timestamp_micros(now_us)
        .single()
        .unwrap_or_else(|| Utc.timestamp_micros(0).single().expect("epoch"));
    let first = Utc
        .with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
        .single()
        .expect("the first of a month exists");
    (0..MONTHS)
        .filter_map(|back| first.checked_sub_months(Months::new(back)))
        .map(|month| format!("{:04}-{:02}", month.year(), month.month()))
        .collect()
}

/// One partition's rows. A quarantined file makes the whole partition unreadable
/// here — a partial month would read as "no value" for whatever sat in the file.
fn load(root: &Path, partition: &str) -> Result<(u64, Vec<Row>), String> {
    let outcome = read_partition(root, FEATURES_DATASET, partition, Verify::Sha256)
        .map_err(|err| err.to_string())?;
    if let Some(first) = outcome.quarantined.first() {
        return Err(format!(
            "격리된 파일 {}건 — {} ({})",
            outcome.quarantined.len(),
            first.path,
            first.reason
        ));
    }
    let rows = feature_rows(&outcome.batches)
        .map_err(|err| err.to_string())?
        .into_iter()
        .map(|row| Row {
            feature_id: row.feature_id.to_string(),
            version: version_of(row.feature_version),
            ts_ns: row.ts_ns,
            value_kind: row.value_kind.to_string(),
            value: row.value,
            value_raw: row.value_raw,
            value_scale: row.value_scale,
            sample_n: row.sample_n,
            available_at_ns: row.available_at_ns,
            quality: row.quality.to_string(),
        })
        .collect();
    Ok((outcome.generation, rows))
}

/// `major.minor.patch` → numbers; the row rules already refuse a malformed one.
fn version_of(text: &str) -> (u32, u32, u32) {
    let mut parts = text.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn iso(ns: i64) -> Value {
    rfc3339_micros(ns.div_euclid(1_000)).map_or(Value::Null, Value::String)
}

/// `ui.market_context.v1`.
pub fn market_context(lake: &LakeFeatures, now_us: i64) -> ModelOutput {
    let now_ns = now_us.saturating_mul(1_000);
    let mut markets = Map::new();
    let mut files = Vec::new();
    let mut any_rows = false;
    for market in [MarketId::Kr, MarketId::Us] {
        let code = market.code();
        let empty = MarketRead::default();
        let read = lake.markets.get(code).unwrap_or(&empty);
        any_rows |= !read.latest.is_empty();
        markets.insert(code.to_string(), market_block(market, read, now_ns));
        files.push(source_file(market, read));
    }
    let blank_reason = (!any_rows).then(|| {
        "시장 지표가 아직 수집되지 않음 — 수집 작업이 아직 기록을 남기지 않음".to_string()
    });
    ModelOutput {
        data: json!({ "markets": Value::Object(markets), "blank_reason": blank_reason }),
        files,
        volatile: &[],
    }
}

fn market_block(market: MarketId, read: &MarketRead, now_ns: i64) -> Value {
    let mut stale_count = 0usize;
    let mut health_count = 0usize;
    let mut as_of_ns: Option<i64> = None;
    let mut entries = Map::new();
    let mut omitted = [0usize; LATEST_OMITTED.len()];
    for (feature_id, row) in &read.latest {
        let (stale, market_closed, rule, minutes) =
            age_verdict(market, feature_id, row.ts_ns, now_ns, &read.closed);
        let left_out = LATEST_OMITTED
            .iter()
            .position(|(prefix, ..)| feature_id.starts_with(prefix));
        if left_out.is_none_or(|slot| LATEST_OMITTED[slot].2) {
            if counts_for_health(feature_id) {
                health_count += 1;
                stale_count += usize::from(stale);
            }
            as_of_ns = Some(as_of_ns.map_or(row.available_at_ns, |at| at.max(row.available_at_ns)));
        }
        if let Some(slot) = left_out {
            omitted[slot] += 1;
            continue;
        }
        let mut entry = json!({
            "value_kind": row.value_kind,
            "value": row.value,
            "value_raw": row.value_raw,
            "value_scale": row.value_scale,
            "sample_n": row.sample_n,
            "ts": iso(row.ts_ns),
            "available_at": iso(row.available_at_ns),
            "quality": row.quality,
            "stale": stale,
            "market_closed": market_closed,
            "stale_rule": rule,
            "stale_after_minutes": minutes,
        });
        reason_latest(&mut entry, row, rule);
        entries.insert(feature_id.clone(), entry);
    }
    let mut series = Map::new();
    for (feature_id, points) in &read.series {
        let window: Vec<&Row> = points.iter().collect();
        let values: Vec<f64> = window.iter().filter_map(|row| row.number()).collect();
        series.insert((*feature_id).to_string(), series_block(&window, &values));
    }
    let (status, health, blank_reason) = if read.latest.is_empty() {
        let reason = read.problems.first().cloned().unwrap_or_else(|| {
            "이 시장의 지표가 아직 수집되지 않음 — 수집 작업이 아직 기록을 남기지 않음".to_string()
        });
        (
            "MISSING",
            if read.problems.is_empty() {
                Value::Null
            } else {
                json!("BROKEN")
            },
            Some(reason),
        )
    } else {
        let health = if !read.problems.is_empty() || (stale_count > 0 && stale_count < health_count)
        {
            "PARTIAL"
        } else if health_count > 0 && stale_count == health_count {
            "STALE"
        } else {
            "LIVE"
        };
        let reason = (!read.problems.is_empty()).then(|| read.problems.join(" · "));
        ("VALID", json!(health), reason)
    };
    let mut state = json!({
        "status": status,
        "health": health,
        "error_code": null,
        "as_of": as_of_ns.map_or(Value::Null, iso),
        "as_of_date": null,
        "as_of_basis": as_of_ns.map(|_| "LAKE_AVAILABLE_AT"),
        "blank_reason": blank_reason,
    });
    reason_state(&mut state, market, read);
    json!({
        "state": state,
        "partitions_read": read.partitions,
        "latest": Value::Object(entries),
        "latest_omitted": LATEST_OMITTED
            .iter()
            .zip(omitted)
            .filter(|(_, count)| *count > 0)
            .map(|((prefix, reason, _), count)| json!({ "prefix": prefix, "count": count, "reason": reason }))
            .collect::<Vec<_>>(),
        "series": Value::Object(series),
    })
}

/// One series with its display statistics — computed here, over the points served,
/// so the desk only draws (`plan/UI.md` "UI 는 표현만"): the change from the
/// previous point and the latest value's percentile rank within the window (share
/// of points at or below it). These are display facts about the served window, not
/// runner features — a feature the runner reads is computed by a job into the lake.
fn series_block(window: &[&Row], values: &[f64]) -> Value {
    let latest = values.last().copied();
    let change = match values {
        [.., previous, last] => Some(last - previous),
        _ => None,
    };
    let percentile = latest.map(|last| {
        let at_or_below = values.iter().filter(|value| **value <= last).count();
        // usize → f64 is exact for a few hundred points.
        #[allow(clippy::cast_precision_loss)]
        let share = at_or_below as f64 / values.len() as f64;
        (share * 1000.0).round() / 10.0
    });
    let mut block = json!({
        "points": window
            .iter()
            .map(|row| json!([iso(row.ts_ns), row.number()]))
            .collect::<Vec<_>>(),
        "window_points": values.len(),
        "first_ts": window.first().map_or(Value::Null, |row| iso(row.ts_ns)),
        "change": change,
        "percentile": percentile,
    });
    let have = u64::try_from(values.len()).ok();
    blank::reason_nulls(&mut block, |key| match key {
        "first_ts" | "percentile" if values.is_empty() => blank::not_ready(
            "값 있는 점이 아직 없음 — 첫 점·백분위를 낼 수 없음",
            have,
            Some(1),
            "점",
        ),
        "change" => blank::not_ready("직전 점이 없어 변화량을 낼 수 없음", have, Some(2), "점"),
        "first_ts" => instant_blank("lake features.v1 ts_ns"),
        _ => column_blank(key, "ui.market_context.v1 series"),
    });
    block
}

// ── SB-52: why a market-context cell is blank ────────────────────────────────
//
// Read from the lake row behind the cell (`stock_domain::feature_rows`: one value column per
// kind, a row without a value is the collector's MISSING/UNSUPPORTED), from the age rule that
// judged it, and from what this reader read of the market's partitions.

/// A cell of `source` this reader left blank with no cause defined for it — names the field.
fn column_blank(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// A recorded instant (ns) that RFC 3339 cannot write ([`iso`]).
fn instant_blank(source: &str) -> Value {
    blank::unjudgeable(
        "기록된 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
        source,
        "범위 밖",
    )
}

/// Why each blank cell of one `latest` entry is blank: `features.v1` keeps a float kind
/// (`RATIO`/`STAT`/`PROB`) in `value` and a fixed-point kind (`PRICE`/`MONEY`/`QTY`) in
/// `value_raw` + `value_scale`; a row without either is the collector's own `MISSING` /
/// `UNSUPPORTED`; `sample_n` is stated only when meaningful; only the `age` rule counts minutes.
fn reason_latest(entry: &mut Value, row: &Row, rule: &str) {
    let has_value = row.number().is_some();
    let kind = row.value_kind.as_str();
    blank::reason_nulls(entry, |key| match key {
        "value" | "value_raw" | "value_scale" if !has_value => blank::unjudgeable(
            format!("수집기가 값 없이 기록한 행(품질 {})", row.quality),
            "lake features.v1",
            &row.quality,
        ),
        "value" => blank::not_applicable(format!(
            "{kind} 값은 정수(value_raw ÷ 10^value_scale)로 저장 — 실수 칸(value) 없음"
        )),
        "value_raw" | "value_scale" => blank::not_applicable(format!(
            "{kind} 값은 실수(value)로 저장 — 정수·자릿수 칸 없음"
        )),
        "sample_n" => blank::not_applicable(
            "수집기가 관측 수(sample_n)를 싣지 않은 값 — 관측 수는 의미 있을 때만 적는 칸",
        ),
        "stale_after_minutes" => blank::not_applicable(match rule {
            "kr_session" => {
                "장중에만 움직이는 국장 값 — 분 한도 대신 KRX 세션 규칙(장중 15분, 장 밖은 마지막 세션 마감값)으로 판정"
            }
            "kr_daily" => {
                "국장 일 종가 — 분 한도 대신 오늘 전 마지막 세션의 종가인지로 판정(08:00 KST 전은 그 전 세션)"
            }
            "kr_preopen" => {
                "국장 장전 예상치 — 분 한도 대신 그날 정규장 시작(09:00 KST) 전까지 유효"
            }
            _ => "이 판정 규칙에는 분 한도가 없음",
        }),
        "ts" => instant_blank("lake features.v1 ts_ns"),
        "available_at" => instant_blank("lake features.v1 available_at_ns"),
        _ => column_blank(key, "ui.market_context.v1 latest"),
    });
}

/// Why each blank cell of a market's `state` is blank: this reader's verdict has no error code
/// (a read problem is the sentence) and its time is the newest receipt (`available_at`), never
/// a date; a market with no row has no time or health — never read, or its partitions unread.
fn reason_state(state: &mut Value, market: MarketId, read: &MarketRead) {
    let empty = read.latest.is_empty();
    let problems = read.problems.join(" · ");
    let source = format!(
        "data/lake/features/features/market={}/scope=MARKET",
        market.code()
    );
    blank::reason_nulls(state, |key| match key {
        "error_code" if !problems.is_empty() => blank::unjudgeable(
            "lake 읽기 문제는 문장(blank_reason)으로만 실림 — 오류 코드 체계 없음",
            &source,
            "코드 없음",
        ),
        "error_code" => blank::not_applicable("lake 읽기 오류 없음 — 오류 코드 없음"),
        "as_of_date" => blank::not_applicable(
            "시장 맥락의 시각은 적재 시각(as_of)으로 실림 — 날짜만 쓰는 칸 아님",
        ),
        "as_of" | "as_of_basis" | "health" if empty && !problems.is_empty() => blank::error(
            "이 시장의 지표 기록을 읽지 못함 — 값·적재 시각 없음",
            &source,
            &problems,
            None,
        ),
        "as_of" | "as_of_basis" | "health" if empty => blank::not_ready(
            "이 시장의 지표가 아직 수집되지 않음 — 수집 작업이 아직 기록을 남기지 않음",
            None,
            None,
            "",
        ),
        "as_of" => instant_blank("lake features.v1 available_at_ns"),
        _ => column_blank(key, "ui.market_context.v1 state"),
    });
}

fn source_file(market: MarketId, read: &MarketRead) -> SourceFile {
    let (name, path) = match market {
        MarketId::Kr => (
            "lake_features_kr",
            "data/lake/features/features/market=KR/scope=MARKET",
        ),
        MarketId::Us => (
            "lake_features_us",
            "data/lake/features/features/market=US/scope=MARKET",
        ),
    };
    let (status, blank_reason) = if !read.problems.is_empty() {
        (SourceStatus::Unreadable, Some(read.problems.join(" · ")))
    } else if read.partitions == 0 {
        (
            SourceStatus::Missing,
            Some(
                "이 시장의 지표가 아직 수집되지 않음 — 수집 작업이 아직 기록을 남기지 않음"
                    .to_string(),
            ),
        )
    } else {
        (SourceStatus::Ok, None)
    };
    SourceFile {
        name,
        path: path.to_string(),
        mtime: None,
        status,
        blank_reason,
    }
}
