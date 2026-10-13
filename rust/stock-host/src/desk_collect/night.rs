//! The KR night-market axis (`live_axes._kr_night_live` over
//! `stockbot/markets/kr/sources/night_market.py` `NightMarketProvider.snapshot()`): what Samsung,
//! SK hynix and Hyundai trade at while KRX is closed, the KOSPI200 night future, USD/KRW, and a
//! night fear/greed gauge whose every ingredient is published with its own observation time.
//!
//! # Sources (each fail-soft on its own)
//!
//! * Tokenized perps — Binance USD-M `premiumIndex` (one call a symbol) and Hyperliquid's `xyz`
//!   dex `metaAndAssetCtxs` (one POST). Binance first, Hyperliquid the fallback and the cross
//!   check (`cross_venue_diff_pct`); Hyperliquid's `xyz:KR200` is published apart as the
//!   offshore index perp — it is not the KRX night future.
//! * Yahoo chart quotes ([`fetch_yahoo_quotes`]): USD/KRW, VIX and the Samsung GDR in one read;
//!   one failed symbol fails the whole read, as in Python.
//! * KIS through `ctx.kis`: the near-month KOSPI200 night future (`FHMIF10000000`, division `CM`;
//!   its change is against the base price `futs_sdpr`, not the previous close) and, outside the
//!   KR manage window, one daily-chart page (`FHKST03010100`) for a symbol whose stored close is
//!   missing or older than the expected last KR trading day. Without a client only these two are
//!   blank; the keyless parts run.
//! * The regular-session close (the denominator of every KRW % change) from the analysis lake
//!   beside `ctx.observe_dir` (`resolve_regular_close`): the latest `1d` chart's last bar
//!   (`stock_analysis::charts`), else the stored company analysis' `market_snapshot.price`
//!   (`stock_analysis::deep`). No denominator, a stale one, or no USD/KRW → the row keeps its
//!   price and says why it has no change (`status`, `blank_reason`).
//!
//! A row number that overflows on a hostile answer (mark × rate beyond f64) is not published as a
//! bare `null`: the row is `NON_FINITE` and names the cells ([`flag_non_finite`]) — Python carried
//! the infinity and its store then refused the whole publish.
//!
//! # One-shot
//!
//! The provider's last-good caches (marks, quotes, the futures quote, closes, the verified-close
//! and refetch-gap maps) are empty in a fresh process and are not ported. The context's clock is
//! read where Python read the wall clock: once for the snapshot's instant (`as_of`, the expected
//! trading day, the contract, the manage window, the gauge's session gate and ages), once after
//! the Hyperliquid answer (its marks' time) and once after the KIS night-futures answer (its
//! `observed_at_utc` and `session_state`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{
    DateTime, Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike, Utc,
    Weekday,
};
use serde_json::{Map, Value, json};
use stock_analysis::charts::LatestRow;
use stock_data::calendar::market_tz;
use stock_data::screen::pyf::py_sum;
use stock_domain::market::MarketId;
use stock_stream::error::StreamError;
use stock_stream::tape::QuoteApi;

use super::clock::iso_utc;
use super::yahoo::{USDKRW_YAHOO_SYMBOL, fetch_yahoo_quotes, finite_text};
use super::{DeskContext, PublicJson};
use crate::legacy_import::desk_projection::pyv::{
    finite, float_value, format_g, from_timestamp, isoformat_utc, str_or_empty,
};
use crate::legacy_import::py::{
    fromisoformat_utc, py_clip, py_fixed, py_float_repr, py_round, py_str, py_strip, truthy,
};

/// `NIGHT_MARKET_SCHEMA`.
const NIGHT_MARKET_SCHEMA: &str = "kr_night_live.v1";
/// The section's `source`.
const SOURCE: &str = "binance+hyperliquid+yahoo+kis";
/// `BINANCE_PREMIUM_INDEX_URL`.
const BINANCE_PREMIUM_INDEX_URL: &str = "https://fapi.binance.com/fapi/v1/premiumIndex";
/// `HYPERLIQUID_INFO_URL`.
const HYPERLIQUID_INFO_URL: &str = "https://api.hyperliquid.xyz/info";
/// `HYPERLIQUID_XYZ_DEX`: the builder dex the stock perps live on (without it the crypto
/// universe answers).
const HYPERLIQUID_XYZ_DEX: &str = "xyz";
/// `_HTTP_TIMEOUT_SEC` of the Binance and Hyperliquid calls.
const HTTP_TIMEOUT: Duration = Duration::from_secs(4);
/// `NIGHT_FUTURES_TR`.
const NIGHT_FUTURES_TR: &str = "FHMIF10000000";
/// `NIGHT_FUTURES_PATH`.
const NIGHT_FUTURES_PATH: &str = "/uapi/domestic-futureoption/v1/quotations/inquire-price";
/// `NIGHT_MARKET_DIV`: the night session's market division.
const NIGHT_MARKET_DIV: &str = "CM";
/// `NIGHT_CHANGE_BASIS`.
const NIGHT_CHANGE_BASIS: &str =
    "기준가(futs_sdpr) 대비 — 야간세션은 T+1 거래일 소속이라 전일 종가가 아니다";
/// The daily chart TR (`KisTrIds.daily_chart`, the same on paper and prod).
const DAILY_CHART_TR: &str = "FHKST03010100";
/// `kis_daily_records.DAILY_CHART_PATH`.
const DAILY_CHART_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice";
/// `VIX_YAHOO_SYMBOL`.
const VIX_YAHOO_SYMBOL: &str = "^VIX";
/// `SESSION_OPEN`.
const SESSION_OPEN: &str = "OPEN";
/// `SESSION_CLOSED`.
const SESSION_CLOSED: &str = "CLOSED";
/// `STATUS_OK`.
const STATUS_OK: &str = "OK";
/// `STATUS_NO_LOCAL_CLOSE`: a night price, no regular-session close stored.
const STATUS_NO_LOCAL_CLOSE: &str = "NO_LOCAL_CLOSE";
/// `STATUS_NO_QUOTE`: no night price.
const STATUS_NO_QUOTE: &str = "NO_QUOTE";
/// `STATUS_NO_FX`: no USD/KRW, no KRW conversion.
const STATUS_NO_FX: &str = "NO_FX";
/// `STATUS_STALE_LOCAL_CLOSE`: the stored close is older than the last KR trading day.
const STATUS_STALE_LOCAL_CLOSE: &str = "STALE_LOCAL_CLOSE";
/// A row whose converted value overflowed on a hostile answer ([`flag_non_finite`]; Python
/// carried the infinity and its store refused the whole publish).
const STATUS_NON_FINITE: &str = "NON_FINITE";
/// `INDEX_PERP_HL_NAME`: the offshore KOSPI200 perp (not the KRX night future).
const INDEX_PERP_HL_NAME: &str = "xyz:KR200";
/// `INDEX_PERP_LABEL`.
const INDEX_PERP_LABEL: &str = "KOSPI200 perp(Hyperliquid xyz · 역외)";
/// `INDEX_PERP_BASIS`.
const INDEX_PERP_BASIS: &str = "24시간 전 대비(prevDayPx)";
/// `CHANGE_FULL_SCALE_PCT`: ±3 % maps to 0 / 100.
const CHANGE_FULL_SCALE_PCT: f64 = 3.0;
/// `VIX_ANCHORS`: level → score, interpolated, clamped outside.
const VIX_ANCHORS: [(f64, f64); 5] = [
    (12.0, 90.0),
    (15.0, 75.0),
    (20.0, 50.0),
    (25.0, 35.0),
    (30.0, 20.0),
];
/// `FEAR_GREED_BANDS` (upper bound exclusive).
const FEAR_GREED_BANDS: [(f64, &str); 5] = [
    (25.0, "공포"),
    (45.0, "위축"),
    (55.0, "중립"),
    (75.0, "탐욕"),
    (100.0, "과열"),
];
/// `UNKNOWN_LABEL`.
const UNKNOWN_LABEL: &str = "판정불가";
/// `FEAR_GREED_CHANGE_MAX_AGE_H`: a change ingredient older than this is excluded.
const FEAR_GREED_CHANGE_MAX_AGE_H: f64 = 6.0;
/// `FEAR_GREED_LEVEL_MAX_AGE_H`: the VIX level's window.
const FEAR_GREED_LEVEL_MAX_AGE_H: f64 = 24.0;
/// `NightMarketProvider._futures` without a KIS client.
const KIS_ABSENT: &str = "KIS quote 자격증명 부재 — KRX 야간선물 조회 불가\
                          (모의 서버는 선물 TR 미지원 · quote 전용 prod 앱키 필요).";
/// `_night_quote_row`'s perp disclaimer.
const PERP_DISCLAIMER: &str = "현금결제 무기한 파생상품의 마크가격; 원주 소유권·배당·의결권 없음.";
/// The rows' no-FX reason.
const NO_FX_REASON: &str = "USD/KRW 환율 미확보 — 원화 환산·등락% 산출 불가.";
/// `snapshot()`'s `fx_reason`.
const FX_MISSING: &str = "USD/KRW(KRW=X) 시세 미확보 — 원화 환산 보류.";
/// `_kr_night_section` when no row priced and no night future.
const ALL_SOURCES_MISSING: &str = "야간 축 전 소스 결손 — 개별 행의 사유를 확인한다.";
/// `compose_fear_greed` with no usable ingredient.
const NO_INGREDIENT: &str = "가용 재료 0건 — 점수를 중립(50)으로 강등하지 않는다.";
/// The night future's exclusion outside the night session.
const SESSION_EXCLUSION: &str = "야간세션 미진행 — 마지막 세션 값이라 재료 제외(시세 표시는 유지).";

/// `TokenizedInstrument`: a KRX share and its perps.
struct Tokenized {
    symbol: &'static str,
    name: &'static str,
    binance: &'static str,
    hyperliquid: &'static str,
}

/// `TOKENIZED_INSTRUMENTS` (`xyz:SKHX` is the one-share line; `xyz:SKHY` is the 0.1-share ADR).
const TOKENIZED_INSTRUMENTS: [Tokenized; 3] = [
    Tokenized {
        symbol: "005930",
        name: "삼성전자",
        binance: "SAMSUNGUSDT",
        hyperliquid: "xyz:SMSN",
    },
    Tokenized {
        symbol: "000660",
        name: "SK하이닉스",
        binance: "SKHYNIXUSDT",
        hyperliquid: "xyz:SKHX",
    },
    Tokenized {
        symbol: "005380",
        name: "현대차",
        binance: "HYUNDAIUSDT",
        hyperliquid: "xyz:HYUNDAI",
    },
];

/// `GdrInstrument`: `ratio` = shares one DR stands for.
struct Gdr {
    symbol: &'static str,
    name: &'static str,
    yahoo: &'static str,
    ratio: f64,
}

/// `GDR_INSTRUMENTS`.
const GDR_INSTRUMENTS: [Gdr; 1] = [Gdr {
    symbol: "005930",
    name: "삼성전자 GDR",
    yahoo: "SMSN.IL",
    ratio: 25.0,
}];

/// `VenueMark`: one venue's mark and the time that venue gave for it.
#[derive(Clone, Debug)]
struct VenueMark {
    venue: &'static str,
    price_usd: f64,
    fetched_at_utc: Option<String>,
    prev_day_px: Option<f64>,
}

/// Marks by venue symbol.
type Marks = BTreeMap<String, VenueMark>;

/// Yahoo quote rows by symbol.
type Quotes = BTreeMap<String, Map<String, Value>>;

/// `RegularClose` (its `source` is never published).
#[derive(Clone, Debug)]
struct RegularClose {
    close_krw: f64,
    close_date: Option<String>,
}

impl RegularClose {
    /// No trading day, or one before `expected` (`YYYY-MM-DD` text order).
    fn older_than(&self, expected: &str) -> bool {
        self.close_date
            .as_deref()
            .is_none_or(|date| date < expected)
    }
}

/// The closes of one snapshot and the stale ones' reasons.
#[derive(Default)]
struct Closes {
    by_symbol: BTreeMap<&'static str, RegularClose>,
    stale: BTreeMap<&'static str, String>,
}

/// `NightQuote`.
#[derive(Clone, Debug)]
struct NightQuote {
    symbol: &'static str,
    name: &'static str,
    venue: Option<&'static str>,
    price_usd: Option<f64>,
    price_krw: Option<f64>,
    close_krw: Option<f64>,
    close_date: Option<String>,
    change_pct: Option<f64>,
    cross_venue_diff_pct: Option<f64>,
    fetched_at_utc: Option<String>,
    status: &'static str,
    blank_reason: Option<String>,
}

/// `NightFuturesQuote` (also the index perp's shape).
#[derive(Clone, Debug)]
struct FuturesQuote {
    contract_code: String,
    contract_name: Option<String>,
    market_div: &'static str,
    price: f64,
    base_price: Option<f64>,
    change: Option<f64>,
    change_pct: Option<f64>,
    change_basis: &'static str,
    last_trade_date: Option<String>,
    session_state: &'static str,
    observed_at_utc: String,
}

/// `FearGreedComponent`.
struct Component {
    key: &'static str,
    label: &'static str,
    value: Option<f64>,
    unit: &'static str,
    score: Option<f64>,
    available: bool,
    detail: String,
    observed_at_utc: Option<String>,
}

/// `FearGreedGauge`.
struct Gauge {
    score: Option<f64>,
    label: &'static str,
    available_count: usize,
    components: Vec<Component>,
    blank_reason: Option<&'static str>,
}

/// `compose_fear_greed`'s keyword arguments.
struct GaugeInputs {
    night_futures_pct: Option<f64>,
    tokenized_pcts: Vec<f64>,
    us_futures_pcts: Vec<f64>,
    vix_level: Option<f64>,
    gdr_pcts: Vec<f64>,
    night_futures_observed_at: Option<String>,
    night_futures_session: &'static str,
    tokenized_observed_at: Option<String>,
    us_futures_observed_at: Option<String>,
    vix_observed_at: Option<String>,
    gdr_observed_at: Option<String>,
}

/// `NightMarketSnapshot`.
struct Snapshot {
    tokenized: Vec<NightQuote>,
    gdr: Vec<NightQuote>,
    night_futures: Option<FuturesQuote>,
    night_futures_blank_reason: Option<String>,
    index_perp: Option<FuturesQuote>,
    fear_greed: Gauge,
    usdkrw: Option<f64>,
    usdkrw_blank_reason: Option<&'static str>,
    as_of: String,
}

// ── time rules (KST wall clock; no KR holiday table, as in Python) ──────────────────────────

/// The KST wall time of an instant.
fn kst(now: DateTime<Utc>) -> NaiveDateTime {
    now.with_timezone(&market_tz(MarketId::Kr)).naive_local()
}

fn hm(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).unwrap_or(NaiveTime::MIN)
}

fn is_weekend(day: Weekday) -> bool {
    matches!(day, Weekday::Sat | Weekday::Sun)
}

/// `futures_expiry_kst`: the second Thursday of the month, 15:45 KST.
fn futures_expiry_kst(year: i32, month: u32) -> Option<NaiveDateTime> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let offset = (3 + 7 - first.weekday().num_days_from_monday()) % 7;
    first
        .checked_add_days(Days::new(u64::from(offset + 7)))?
        .and_hms_opt(15, 45, 0)
}

/// `near_month_futures_contract`: (code `A01` + year digit + month, `YYYYMM`) of the first
/// quarterly contract whose rollover is still ahead.
fn near_month_contract(now: DateTime<Utc>) -> (String, String) {
    let moment = kst(now);
    let (year, month) = [moment.year(), moment.year() + 1]
        .into_iter()
        .flat_map(|year| [3_u32, 6, 9, 12].map(|month| (year, month)))
        .find(|(year, month)| {
            futures_expiry_kst(*year, *month).is_some_and(|expiry| expiry > moment)
        })
        // Unreachable: next year's March expiry is always ahead.
        .unwrap_or((moment.year() + 1, 12));
    (
        format!("A01{}{month:02}", year.rem_euclid(10)),
        format!("{year}{month:02}"),
    )
}

/// `night_session_state`: weekdays 18:00 KST through 05:00 the next morning.
fn night_session_state(now: DateTime<Utc>) -> &'static str {
    let local = kst(now);
    let weekday = local.weekday().num_days_from_monday();
    if local.hour() >= 18 && weekday <= 4 {
        return SESSION_OPEN;
    }
    if local.hour() < 5 && (1..=5).contains(&weekday) {
        return SESSION_OPEN;
    }
    SESSION_CLOSED
}

/// `expected_last_kr_trade_date`: today from 16:00 KST, else the day before; weekends step back.
fn expected_last_kr_trade_date(now: DateTime<Utc>) -> String {
    let local = kst(now);
    let mut day = local.date();
    if local.hour() < 16 {
        day = day.pred_opt().unwrap_or(day);
    }
    while is_weekend(day.weekday()) {
        match day.pred_opt() {
            Some(before) => day = before,
            None => break,
        }
    }
    day.format("%Y-%m-%d").to_string()
}

/// `time_utils.is_kr_manage_session` without a calendar: a weekday, 09:00 ≤ KST < 15:40.
fn is_kr_manage_session(now: DateTime<Utc>) -> bool {
    let local = kst(now);
    let time = local.time();
    !is_weekend(local.weekday()) && time >= hm(9, 0) && time < hm(15, 40)
}

/// `_pct`: change of `now` against `base` in percent; no base, no change.
fn pct(now: f64, base: f64) -> Option<f64> {
    if base <= 0.0 {
        None
    } else {
        Some((now / base - 1.0) * 100.0)
    }
}

/// `_epoch_ms_to_iso`.
fn epoch_ms_to_iso(value: Option<&Value>) -> Option<String> {
    finite_text(value)
        .filter(|ms| *ms > 0.0)
        .and_then(|ms| from_timestamp(ms / 1000.0))
        .and_then(isoformat_utc)
}

/// `oldest_observed_iso`: the earliest of the times as given; any missing, unreadable or naive
/// one makes it unknown.
fn oldest_observed_iso<'a>(values: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    let mut oldest: Option<(i64, &str)> = None;
    for value in values {
        let text = value.filter(|text| !text.is_empty())?;
        let (instant, aware) = fromisoformat_utc(text)?;
        if !aware {
            return None;
        }
        if oldest.is_none_or(|(held, _)| instant < held) {
            oldest = Some((instant, text));
        }
    }
    oldest.map(|(_, text)| text.to_owned())
}

// ── the analysis lake (resolve_regular_close) ─────────────────────────────────────────────

/// `paths.analysis_lake_dir`: `<data>/lake/analysis` ([`stock_analysis::ANALYSIS_LAKE`]) beside an
/// `observe` folder, else inside it.
fn analysis_lake_dir(observe_dir: &Path) -> PathBuf {
    let base = if observe_dir
        .file_name()
        .is_some_and(|name| name == "observe")
    {
        observe_dir.parent().unwrap_or(Path::new(""))
    } else {
        observe_dir
    };
    base.join(stock_analysis::ANALYSIS_LAKE)
}

/// `analysis_lake.latest_chart_document(observe_dir, "KR", symbol, "1d")` over the pointers read
/// once a run (`None` = unreadable, as Python's logged `None`).
fn latest_chart_document(
    lake: &Path,
    pointers: Option<&[LatestRow]>,
    symbol: &str,
) -> Option<Map<String, Value>> {
    let pointer = pointers?
        .iter()
        .find(|row| row.market == "KR" && row.symbol == symbol && row.interval == "1d")?;
    let mut found =
        stock_analysis::charts::get_series(lake, std::slice::from_ref(&pointer.bar_set_id)).ok()?;
    let row = found.remove(&pointer.bar_set_id)?;
    match serde_json::from_str::<Value>(&row.document) {
        Ok(Value::Object(document)) => Some(document),
        _ => None,
    }
}

/// `analysis_lake.stored_analysis_document(observe_dir, "KR", symbol)`.
fn stored_analysis_document(lake: &Path, symbol: &str) -> Option<Map<String, Value>> {
    let row = stock_analysis::deep::get(lake, "KR", symbol, None).ok()??;
    stock_analysis::deep::parse(&row.document).ok()
}

/// `resolve_regular_close`: the latest daily chart's last bar, else the stored analysis'
/// `market_snapshot.price`; never a fetch.
fn resolve_regular_close(
    lake: &Path,
    pointers: Option<&[LatestRow]>,
    symbol: &str,
) -> Option<RegularClose> {
    if let Some(chart) = latest_chart_document(lake, pointers, symbol)
        && let Some(Value::Array(bars)) = chart.get("bars")
        && let Some(Value::Object(last)) = bars.last()
        && let Some(close) = finite_text(last.get("close")).filter(|close| *close > 0.0)
    {
        return Some(RegularClose {
            close_krw: close,
            close_date: last.get("date").filter(|date| truthy(date)).map(py_str),
        });
    }
    let analysis = stored_analysis_document(lake, symbol)?;
    let Some(Value::Object(snapshot)) = analysis.get("market_snapshot") else {
        return None;
    };
    let close = finite_text(snapshot.get("price")).filter(|close| *close > 0.0)?;
    let close_date = match snapshot.get("price_as_of") {
        Some(Value::String(as_of)) if !as_of.is_empty() => Some(py_clip(as_of, 10)),
        _ => None,
    };
    Some(RegularClose {
        close_krw: close,
        close_date,
    })
}

/// `_fresher_close(fetched, held)`: the later trading day; a tie keeps `fetched`.
fn fresher_close(fetched: RegularClose, held: Option<RegularClose>) -> RegularClose {
    match held {
        Some(held)
            if held.close_date.as_deref().unwrap_or("")
                > fetched.close_date.as_deref().unwrap_or("") =>
        {
            held
        }
        _ => fetched,
    }
}

// ── KIS ────────────────────────────────────────────────────────────────────────────────

/// `kis_daily_records.parse_daily_bars` → its last bar (`fetch_daily_history(target_bars=1)`):
/// the latest trading day among the usable rows, its first row; `(YYYYMMDD, close)`.
fn latest_daily_bar(rows: &[Value]) -> Option<(String, f64)> {
    let mut latest: Option<(String, f64)> = None;
    for row in rows {
        let Value::Object(row) = row else {
            continue;
        };
        let raw_date = row.get("stck_bsop_date").map_or_else(String::new, py_str);
        let date = py_strip(&raw_date);
        if date.len() != 8 || !date.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let price = |key: &str| finite_text(row.get(key)).filter(|value| *value > 0.0);
        let (Some(open), Some(high), Some(low), Some(close)) = (
            price("stck_oprc"),
            price("stck_hgpr"),
            price("stck_lwpr"),
            price("stck_clpr"),
        ) else {
            continue;
        };
        if finite_text(row.get("acml_vol")).is_none_or(|volume| volume < 0.0) {
            continue;
        }
        // `ohlcv_issue_values`: open and close inside [low, high] within a relative tolerance.
        let tolerance = 1e-9 * high.abs().max(low.abs()).max(1.0);
        if high < open.max(close) - tolerance
            || low > open.min(close) + tolerance
            || high < low - tolerance
        {
            continue;
        }
        if latest.as_ref().is_none_or(|(held, _)| date > held.as_str()) {
            latest = Some((date.to_owned(), close));
        }
    }
    latest
}

/// `fetch_kis_regular_close`: one daily-chart page (the last 14 KST days) → its latest
/// completed bar.
///
/// # Errors
///
/// The KIS call failed (Python's exception, which the snapshot logs and ignores).
async fn fetch_kis_regular_close<A: QuoteApi>(
    kis: &mut A,
    symbol: &str,
    now: DateTime<Utc>,
) -> Result<Option<RegularClose>, StreamError> {
    let local = kst(now);
    let end = local.format("%Y%m%d").to_string();
    let start = local
        .checked_sub_signed(TimeDelta::days(14))
        .unwrap_or(local)
        .format("%Y%m%d")
        .to_string();
    let payload = kis
        .get(
            DAILY_CHART_PATH,
            DAILY_CHART_TR,
            &[
                ("FID_COND_MRKT_DIV_CODE", "J"),
                ("FID_INPUT_ISCD", symbol),
                ("FID_INPUT_DATE_1", start.as_str()),
                ("FID_INPUT_DATE_2", end.as_str()),
                ("FID_PERIOD_DIV_CODE", "D"),
                ("FID_ORG_ADJ_PRC", "0"),
            ],
        )
        .await?;
    let rows = match payload.get("output2") {
        Some(Value::Array(rows)) => rows.as_slice(),
        _ => &[],
    };
    Ok(latest_daily_bar(rows).map(|(date, close)| RegularClose {
        close_krw: close,
        close_date: Some(format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..8])),
    }))
}

/// `_first_finite`.
fn first_finite(body: &Map<String, Value>, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|key| finite_text(body.get(*key)))
}

/// `_signed`: the magnitude signed by `prdy_vrss_sign`; an unknown code drops it.
fn signed(magnitude: Option<f64>, sign_code: &str) -> Option<f64> {
    let magnitude = magnitude?.abs();
    match sign_code {
        "1" | "2" => Some(magnitude),
        "4" | "5" => Some(-magnitude),
        "3" => Some(0.0),
        _ => None,
    }
}

/// `str(value or "").strip() or None`.
fn stripped_text(value: Option<&Value>) -> Option<String> {
    let text = str_or_empty(value);
    let text = py_strip(&text);
    (!text.is_empty()).then(|| text.to_owned())
}

/// `parse_kis_night_futures` (division `CM`): `output1` only — never the index outputs — and
/// only when its name or last trading day names the requested contract. The answer has no time
/// field: `observed` (the clock once it arrived) stamps it and names its session.
fn parse_kis_night_futures(
    payload: &Value,
    code: &str,
    yyyymm: &str,
    observed: DateTime<Utc>,
) -> Option<FuturesQuote> {
    let Some(Value::Object(body)) = payload.get("output1") else {
        return None;
    };
    let price = first_finite(body, &["futs_prpr", "stck_prpr"]).filter(|price| *price > 0.0)?;
    let name = stripped_text(body.get("hts_kor_isnm"));
    let last_trade_date = stripped_text(body.get("futs_last_tr_date"));
    let identified = name.as_deref().is_some_and(|name| name.contains(yyyymm))
        || last_trade_date
            .as_deref()
            .is_some_and(|date| date.starts_with(yyyymm));
    if !identified {
        return None;
    }
    let raw_sign = body.get("prdy_vrss_sign").map_or_else(String::new, py_str);
    let sign_code = py_strip(&raw_sign);
    Some(FuturesQuote {
        contract_code: code.to_owned(),
        contract_name: name,
        market_div: NIGHT_MARKET_DIV,
        price,
        base_price: finite_text(body.get("futs_sdpr")),
        change: signed(
            first_finite(body, &["futs_prdy_vrss", "prdy_vrss"]),
            sign_code,
        ),
        change_pct: signed(
            first_finite(body, &["futs_prdy_ctrt", "prdy_ctrt"]),
            sign_code,
        ),
        change_basis: NIGHT_CHANGE_BASIS,
        last_trade_date,
        session_state: night_session_state(observed),
        observed_at_utc: iso_utc(observed),
    })
}

/// `NightMarketProvider._futures` in a fresh process: the night future (contract chosen at
/// `now`, the snapshot's instant), or why not.
async fn fetch_night_futures<H, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    now: DateTime<Utc>,
) -> (Option<FuturesQuote>, Option<String>) {
    let Some(kis) = ctx.kis.as_mut() else {
        return (None, Some(KIS_ABSENT.to_owned()));
    };
    let (code, yyyymm) = near_month_contract(now);
    let answer = kis
        .get(
            NIGHT_FUTURES_PATH,
            NIGHT_FUTURES_TR,
            &[
                ("FID_COND_MRKT_DIV_CODE", NIGHT_MARKET_DIV),
                ("FID_INPUT_ISCD", code.as_str()),
            ],
        )
        .await;
    let observed = ctx.now();
    // `fetch_kis_night_futures` turns a failed call into `None`, like an empty answer.
    let quote = answer
        .ok()
        .and_then(|payload| parse_kis_night_futures(&payload, &code, &yyyymm, observed));
    match quote {
        Some(quote) => (Some(quote), None),
        None => (
            None,
            Some(format!(
                "KRX 야간선물({code}·{yyyymm}) 시세 없음 — 응답 공백이거나 요청 계약과 신원 \
                 불일치. 지수값으로 대체하지 않는다."
            )),
        ),
    }
}

/// The closes of every wanted symbol (`snapshot()`'s close loop in a fresh process): the lake's,
/// refetched once from KIS when missing or older than the expected last trading day.
async fn regular_closes<H, A: QuoteApi>(ctx: &mut DeskContext<H, A>, now: DateTime<Utc>) -> Closes {
    let expected = expected_last_kr_trade_date(now);
    let manage = is_kr_manage_session(now);
    let lake = analysis_lake_dir(&ctx.observe_dir);
    let pointers = stock_analysis::charts::latest(&lake).ok();
    let mut wanted: Vec<&'static str> = Vec::new();
    for symbol in TOKENIZED_INSTRUMENTS
        .iter()
        .map(|inst| inst.symbol)
        .chain(GDR_INSTRUMENTS.iter().map(|inst| inst.symbol))
    {
        if !wanted.contains(&symbol) {
            wanted.push(symbol);
        }
    }
    let mut closes = Closes::default();
    for symbol in wanted {
        let mut close = resolve_regular_close(&lake, pointers.as_deref(), symbol);
        let outdated = close
            .as_ref()
            .is_none_or(|close| close.older_than(&expected));
        let mut verified = false;
        if outdated
            && !manage
            && let Some(kis) = ctx.kis.as_mut()
            && let Ok(Some(fetched)) = fetch_kis_regular_close(kis, symbol, now).await
        {
            close = Some(fresher_close(fetched, close));
            // KIS' latest completed bar is this expected day's truth, even a holiday's older one.
            verified = true;
        }
        if let Some(close) = close {
            if !verified && close.older_than(&expected) {
                // Python wrote '날짜 미상'; the owner's rule (SB-62) names what is missing instead.
                let held = close
                    .close_date
                    .as_deref()
                    .unwrap_or("날짜가 적히지 않은 종가");
                closes.stale.insert(
                    symbol,
                    format!(
                        "{symbol} 정규장 종가가 낡음(보유 {held} < 기대 최종 거래일 {expected} · \
                         KIS 재확인 실패/보류) — 낡은 분모로 등락%를 만들지 않는다."
                    ),
                );
            }
            closes.by_symbol.insert(symbol, close);
        }
    }
    closes
}

// ── keyless venues ────────────────────────────────────────────────────────────────────

/// `parse_binance_premium_index`: one mark per row with a symbol and a positive finite
/// `markPrice`, its time the venue's `time` (ms).
fn parse_binance_premium_index(payload: &Value) -> Marks {
    let rows: Vec<&Value> = match payload {
        Value::Object(_) => vec![payload],
        Value::Array(items) => items.iter().collect(),
        _ => return Marks::new(),
    };
    let mut out = Marks::new();
    for row in rows {
        let Value::Object(row) = row else {
            continue;
        };
        let symbol = str_or_empty(row.get("symbol"));
        let symbol = py_strip(&symbol);
        let Some(mark) = finite_text(row.get("markPrice")).filter(|mark| *mark > 0.0) else {
            continue;
        };
        if symbol.is_empty() {
            continue;
        }
        out.insert(
            symbol.to_owned(),
            VenueMark {
                venue: "binance",
                price_usd: mark,
                fetched_at_utc: epoch_ms_to_iso(row.get("time")),
                prev_day_px: None,
            },
        );
    }
    out
}

/// `parse_hyperliquid_asset_ctxs`: `[meta, ctxs]` paired by index; the time is the fetch's.
fn parse_hyperliquid_asset_ctxs(payload: &Value, fetched_at_utc: &str) -> Marks {
    let mut out = Marks::new();
    let Value::Array(items) = payload else {
        return out;
    };
    let (Some(Value::Object(meta)), Some(Value::Array(ctxs))) = (items.first(), items.get(1))
    else {
        return out;
    };
    let Some(Value::Array(universe)) = meta.get("universe") else {
        return out;
    };
    for (asset, ctx) in universe.iter().zip(ctxs) {
        let (Value::Object(asset), Value::Object(ctx)) = (asset, ctx) else {
            continue;
        };
        let name = str_or_empty(asset.get("name"));
        let name = py_strip(&name);
        let Some(mark) = finite_text(ctx.get("markPx")).filter(|mark| *mark > 0.0) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        out.insert(
            name.to_owned(),
            VenueMark {
                venue: "hyperliquid",
                price_usd: mark,
                fetched_at_utc: Some(fetched_at_utc.to_owned()),
                prev_day_px: finite_text(ctx.get("prevDayPx")),
            },
        );
    }
    out
}

/// `fetch_binance_marks`: one call a symbol; a failed one is skipped.
async fn binance_marks<H: PublicJson>(http: &H) -> Marks {
    let mut out = Marks::new();
    for inst in &TOKENIZED_INSTRUMENTS {
        if let Ok(payload) = http
            .get_json(
                BINANCE_PREMIUM_INDEX_URL,
                &[("symbol", inst.binance)],
                HTTP_TIMEOUT,
            )
            .await
        {
            out.extend(parse_binance_premium_index(&payload));
        }
    }
    out
}

/// `fetch_hyperliquid_marks`: one POST; a failure is no marks. Hyperliquid states no time, so
/// the marks carry the clock read once the answer is in (`utc_now_iso()` after the call).
async fn hyperliquid_marks<H: PublicJson, A>(ctx: &DeskContext<H, A>) -> Marks {
    let body = json!({"type": "metaAndAssetCtxs", "dex": HYPERLIQUID_XYZ_DEX});
    match ctx
        .http
        .post_json(HYPERLIQUID_INFO_URL, &body, HTTP_TIMEOUT)
        .await
    {
        Ok(payload) => parse_hyperliquid_asset_ctxs(&payload, &ctx.now_iso()),
        Err(_) => Marks::new(),
    }
}

/// `NightMarketProvider._yahoo`: USD/KRW, VIX and the GDRs in one read; a failed read is none.
async fn yahoo_quotes<H: PublicJson>(http: &H) -> Quotes {
    let mut symbols: Vec<(&str, &str)> =
        vec![(USDKRW_YAHOO_SYMBOL, "원/달러"), (VIX_YAHOO_SYMBOL, "VIX")];
    symbols.extend(GDR_INSTRUMENTS.iter().map(|inst| (inst.yahoo, inst.name)));
    let rows = fetch_yahoo_quotes(http, &symbols).await.unwrap_or_default();
    let mut out = Quotes::new();
    for row in rows {
        let Value::Object(row) = row else {
            continue;
        };
        let Some(symbol) = row
            .get("symbol")
            .filter(|symbol| truthy(symbol))
            .map(py_str)
        else {
            continue;
        };
        out.insert(symbol, row);
    }
    out
}

/// `_finite((yahoo.get(symbol) or {}).get("current"))`.
fn yahoo_price(quotes: &Quotes, symbol: &str) -> Option<f64> {
    quotes
        .get(symbol)
        .and_then(|row| finite_text(row.get("current")))
}

/// `(yahoo.get(symbol) or {}).get("market_time_utc")` (the exchange's last trade time).
fn yahoo_time(quotes: &Quotes, symbol: &str) -> Option<String> {
    quotes
        .get(symbol)
        .and_then(|row| row.get("market_time_utc"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

// ── rows ──────────────────────────────────────────────────────────────────────────────

/// `_blank_row`.
fn blank_row(
    symbol: &'static str,
    name: &'static str,
    status: &'static str,
    reason: String,
) -> NightQuote {
    NightQuote {
        symbol,
        name,
        venue: None,
        price_usd: None,
        price_krw: None,
        close_krw: None,
        close_date: None,
        change_pct: None,
        cross_venue_diff_pct: None,
        fetched_at_utc: None,
        status,
        blank_reason: Some(reason),
    }
}

/// `build_tokenized_rows`: Binance first, Hyperliquid the fallback; every gap says why.
fn tokenized_rows(
    binance: &Marks,
    hyperliquid: &Marks,
    closes: &Closes,
    usdkrw: Option<f64>,
) -> Vec<NightQuote> {
    TOKENIZED_INSTRUMENTS
        .iter()
        .map(|inst| {
            let bn = binance.get(inst.binance);
            let hl = hyperliquid.get(inst.hyperliquid);
            let Some(primary) = bn.or(hl) else {
                return blank_row(
                    inst.symbol,
                    inst.name,
                    STATUS_NO_QUOTE,
                    format!(
                        "야간 perp 시세 없음({}·{} 둘 다 미응답).",
                        inst.binance, inst.hyperliquid
                    ),
                );
            };
            let cross = match (bn, hl) {
                (Some(bn), Some(hl)) => pct(hl.price_usd, bn.price_usd),
                _ => None,
            };
            // `... if usdkrw else None` (Python truthiness: none and 0.0 are false).
            let krw_if_fx = usdkrw
                .filter(|rate| *rate != 0.0)
                .map(|rate| py_round(primary.price_usd * rate, 1));
            let held = NightQuote {
                symbol: inst.symbol,
                name: inst.name,
                venue: Some(primary.venue),
                price_usd: Some(py_round(primary.price_usd, 4)),
                price_krw: None,
                close_krw: None,
                close_date: None,
                change_pct: None,
                cross_venue_diff_pct: cross.map(|cross| py_round(cross, 3)),
                fetched_at_utc: primary.fetched_at_utc.clone(),
                status: STATUS_OK,
                blank_reason: None,
            };
            let Some(close) = closes.by_symbol.get(inst.symbol) else {
                return NightQuote {
                    price_krw: krw_if_fx,
                    status: STATUS_NO_LOCAL_CLOSE,
                    blank_reason: Some(format!(
                        "{} 정규장 종가가 로컬에 없음(chart_series·company_analysis 부재) — \
                         등락% 분모를 지어내지 않는다.",
                        inst.symbol
                    )),
                    ..held
                };
            };
            let held = NightQuote {
                close_krw: Some(close.close_krw),
                close_date: close.close_date.clone(),
                ..held
            };
            if let Some(reason) = closes.stale.get(inst.symbol) {
                return NightQuote {
                    price_krw: krw_if_fx,
                    status: STATUS_STALE_LOCAL_CLOSE,
                    blank_reason: Some(reason.clone()),
                    ..held
                };
            }
            let Some(rate) = usdkrw else {
                return NightQuote {
                    status: STATUS_NO_FX,
                    blank_reason: Some(NO_FX_REASON.to_owned()),
                    ..held
                };
            };
            let price_krw = primary.price_usd * rate;
            NightQuote {
                price_krw: Some(py_round(price_krw, 1)),
                change_pct: pct(price_krw, close.close_krw).map(|change| py_round(change, 2)),
                ..held
            }
        })
        .collect()
}

/// Rows whose number overflowed to a non-finite value (only a hostile answer: a mark × rate
/// beyond f64) say so — `NON_FINITE` with the cells named and those cells blank — instead of a
/// bare `null` (JSON cannot carry the infinity).
fn flag_non_finite(rows: Vec<NightQuote>) -> Vec<NightQuote> {
    rows.into_iter()
        .map(|row| {
            let cells = [
                ("price_usd", row.price_usd),
                ("price_krw", row.price_krw),
                ("change_pct", row.change_pct),
                ("cross_venue_diff_pct", row.cross_venue_diff_pct),
            ];
            let bad: Vec<&str> = cells
                .iter()
                .filter(|(_, value)| value.is_some_and(|value| !value.is_finite()))
                .map(|(name, _)| *name)
                .collect();
            if bad.is_empty() {
                return row;
            }
            let keep = |value: Option<f64>| value.filter(|value| value.is_finite());
            NightQuote {
                price_usd: keep(row.price_usd),
                price_krw: keep(row.price_krw),
                change_pct: keep(row.change_pct),
                cross_venue_diff_pct: keep(row.cross_venue_diff_pct),
                status: STATUS_NON_FINITE,
                blank_reason: Some(format!(
                    "{} 계산값이 유한하지 않음({}) — 원천 응답 값이 비정상이라 비워 둠.",
                    row.symbol,
                    bad.join("·")
                )),
                ..row
            }
        })
        .collect()
}

/// `build_gdr_rows`: one share's KRW price = `GDR_USD × USDKRW ÷ ratio`.
fn gdr_rows(yahoo: &Quotes, closes: &Closes, usdkrw: Option<f64>) -> Vec<NightQuote> {
    GDR_INSTRUMENTS
        .iter()
        .map(|inst| {
            let price = yahoo_price(yahoo, inst.yahoo).filter(|price| *price > 0.0);
            let Some(price_usd) = price.filter(|_| inst.ratio > 0.0) else {
                let reason = if inst.ratio > 0.0 {
                    format!("GDR 시세 없음({} 미응답).", inst.yahoo)
                } else {
                    format!(
                        "GDR 비율 설정 오류({} ratio={}) — 환산 불가.",
                        inst.yahoo,
                        py_float_repr(inst.ratio)
                    )
                };
                return blank_row(inst.symbol, inst.name, STATUS_NO_QUOTE, reason);
            };
            let krw_if_fx = usdkrw
                .filter(|rate| *rate != 0.0)
                .map(|rate| py_round(price_usd * rate / inst.ratio, 1));
            let held = NightQuote {
                symbol: inst.symbol,
                name: inst.name,
                venue: Some("lse_iob"),
                price_usd: Some(py_round(price_usd, 4)),
                price_krw: None,
                close_krw: None,
                close_date: None,
                change_pct: None,
                cross_venue_diff_pct: None,
                fetched_at_utc: yahoo_time(yahoo, inst.yahoo),
                status: STATUS_OK,
                blank_reason: None,
            };
            let Some(close) = closes.by_symbol.get(inst.symbol) else {
                return NightQuote {
                    price_krw: krw_if_fx,
                    status: STATUS_NO_LOCAL_CLOSE,
                    blank_reason: Some(format!(
                        "{} 정규장 종가가 로컬에 없음 — 등락% 분모를 지어내지 않는다.",
                        inst.symbol
                    )),
                    ..held
                };
            };
            let held = NightQuote {
                close_krw: Some(close.close_krw),
                close_date: close.close_date.clone(),
                ..held
            };
            if let Some(reason) = closes.stale.get(inst.symbol) {
                return NightQuote {
                    price_krw: krw_if_fx,
                    status: STATUS_STALE_LOCAL_CLOSE,
                    blank_reason: Some(reason.clone()),
                    ..held
                };
            }
            let Some(rate) = usdkrw else {
                return NightQuote {
                    status: STATUS_NO_FX,
                    blank_reason: Some(NO_FX_REASON.to_owned()),
                    ..held
                };
            };
            let price_krw = price_usd * rate / inst.ratio;
            NightQuote {
                price_krw: Some(py_round(price_krw, 1)),
                change_pct: pct(price_krw, close.close_krw).map(|change| py_round(change, 2)),
                ..held
            }
        })
        .collect()
}

/// `NightMarketProvider._index_perp`: the offshore KOSPI200 perp against its 24-hour-ago price.
fn index_perp(hyperliquid: &Marks, now_iso: &str) -> Option<FuturesQuote> {
    let mark = hyperliquid.get(INDEX_PERP_HL_NAME)?;
    // `prev_day_px if prev_day_px and prev_day_px > 0.0 else None`.
    let prev = mark.prev_day_px.filter(|prev| *prev > 0.0);
    Some(FuturesQuote {
        contract_code: INDEX_PERP_HL_NAME.to_owned(),
        contract_name: Some(INDEX_PERP_LABEL.to_owned()),
        market_div: "hyperliquid",
        price: py_round(mark.price_usd, 3),
        base_price: prev,
        change: prev.map(|prev| py_round(mark.price_usd - prev, 3)),
        change_pct: prev
            .and_then(|prev| pct(mark.price_usd, prev))
            .map(|change| py_round(change, 2)),
        change_basis: INDEX_PERP_BASIS,
        last_trade_date: None,
        session_state: SESSION_OPEN,
        observed_at_utc: mark
            .fetched_at_utc
            .clone()
            .filter(|at| !at.is_empty())
            .unwrap_or_else(|| now_iso.to_owned()),
    })
}

// ── the fear/greed gauge ──────────────────────────────────────────────────────────────

/// `_clamp(value)` = `max(0.0, min(100.0, value))`; the inputs here are finite (never NaN, never
/// a signed zero), where `f64::clamp` is the same number.
fn clamp(value: f64) -> f64 {
    value.clamp(0.0, 100.0)
}

/// `score_from_change_pct`: 0 % → 50, ±3 % → 100 / 0, clamped.
fn score_from_change_pct(pct: Option<f64>) -> Option<f64> {
    let pct = pct.filter(|pct| pct.is_finite())?;
    Some(clamp(50.0 + (pct / CHANGE_FULL_SCALE_PCT) * 50.0))
}

/// `score_from_vix`: [`VIX_ANCHORS`] interpolated, clamped outside (low VIX = greed).
fn score_from_vix(level: Option<f64>) -> Option<f64> {
    let level = level.filter(|level| level.is_finite() && *level > 0.0)?;
    if level <= VIX_ANCHORS[0].0 {
        return Some(VIX_ANCHORS[0].1);
    }
    for pair in VIX_ANCHORS.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if level <= x1 {
            let weight = (level - x0) / (x1 - x0);
            return Some(clamp(y0 + (y1 - y0) * weight));
        }
    }
    Some(VIX_ANCHORS[VIX_ANCHORS.len() - 1].1)
}

/// `fear_greed_label`.
fn fear_greed_label(score: f64) -> &'static str {
    if !score.is_finite() {
        return UNKNOWN_LABEL;
    }
    FEAR_GREED_BANDS
        .iter()
        .find(|(upper, _)| score < *upper)
        .map_or(
            FEAR_GREED_BANDS[FEAR_GREED_BANDS.len() - 1].1,
            |(_, label)| *label,
        )
}

/// `_mean` over the finite values (CPython's compensated `sum`).
#[allow(clippy::cast_precision_loss)]
fn mean(values: &[f64]) -> Option<f64> {
    let kept: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if kept.is_empty() {
        None
    } else {
        Some(py_sum(kept.iter().copied()) / kept.len() as f64)
    }
}

/// `_observed_age_hours`: hours since an aware ISO time; anything else is unknown.
#[allow(clippy::cast_precision_loss)]
fn observed_age_hours(observed_at_utc: Option<&str>, now_us: i64) -> Option<f64> {
    let text = observed_at_utc.filter(|text| !text.is_empty())?;
    let (instant, aware) = fromisoformat_utc(text)?;
    if !aware {
        return None;
    }
    // `timedelta.total_seconds()` = whole microseconds / 10**6.
    Some((now_us - instant) as f64 / 1_000_000.0 / 3600.0)
}

/// `_staleness_reason`: why an ingredient is excluded, or `None` when it is fresh.
fn staleness_reason(observed_at_utc: Option<&str>, now_us: i64, max_age_h: f64) -> Option<String> {
    let Some(age) = observed_age_hours(observed_at_utc, now_us) else {
        return Some("관측 시각 미제공 — 신선도 판정 불가로 재료 제외.".to_owned());
    };
    (age > max_age_h).then(|| {
        format!(
            "관측 {}h 전(허용 {}h) — 낡은 값이라 재료 제외.",
            py_fixed(age, 1),
            format_g(max_age_h)
        )
    })
}

/// `_change_component(key, label, pct, detail_ok=, detail_missing=, observed_at_utc=,
/// exclusion=)`: a stale ingredient keeps its value and loses its score.
fn change_component(
    (key, label): (&'static str, &'static str),
    pct: Option<f64>,
    (detail_ok, detail_missing): (&str, &str),
    observed_at_utc: Option<String>,
    exclusion: Option<String>,
) -> Component {
    let score = score_from_change_pct(pct);
    let value = pct.map(|pct| py_round(pct, 3));
    if score.is_some()
        && let Some(exclusion) = exclusion
    {
        return Component {
            key,
            label,
            value,
            unit: "pct",
            score: None,
            available: false,
            detail: exclusion,
            observed_at_utc,
        };
    }
    Component {
        key,
        label,
        value,
        unit: "pct",
        score: score.map(|score| py_round(score, 1)),
        available: score.is_some(),
        detail: if score.is_some() {
            format!(
                "{detail_ok} (±{}% → 0~100 선형·클램프)",
                format_g(CHANGE_FULL_SCALE_PCT)
            )
        } else {
            detail_missing.to_owned()
        },
        observed_at_utc,
    }
}

/// `_vix_component`.
fn vix_component(
    level: Option<f64>,
    observed_at_utc: Option<String>,
    exclusion: Option<String>,
) -> Component {
    let score = score_from_vix(level);
    let value = level.map(|level| py_round(level, 2));
    if score.is_some()
        && let Some(exclusion) = exclusion
    {
        return Component {
            key: "vix",
            label: "VIX 수준",
            value,
            unit: "point",
            score: None,
            available: false,
            detail: exclusion,
            observed_at_utc,
        };
    }
    Component {
        key: "vix",
        label: "VIX 수준",
        value,
        unit: "point",
        score: score.map(|score| py_round(score, 1)),
        available: score.is_some(),
        detail: if score.is_some() {
            "VIX 12→90 · 15→75 · 20→50 · 25→35 · 30→20 선형보간(역방향·클램프)".to_owned()
        } else {
            "VIX 미확보.".to_owned()
        },
        observed_at_utc,
    }
}

/// `compose_fear_greed`: the fresh available ingredients averaged equally, every ingredient
/// published; none available is no score (never a neutral 50).
#[allow(clippy::cast_precision_loss)]
fn compose_fear_greed(inputs: GaugeInputs, now_us: i64) -> Gauge {
    let change_exclusion =
        |at: Option<&str>| staleness_reason(at, now_us, FEAR_GREED_CHANGE_MAX_AGE_H);
    let futures_exclusion = if inputs.night_futures_session == SESSION_OPEN {
        change_exclusion(inputs.night_futures_observed_at.as_deref())
    } else {
        Some(SESSION_EXCLUSION.to_owned())
    };
    let tokenized_exclusion = change_exclusion(inputs.tokenized_observed_at.as_deref());
    let us_exclusion = change_exclusion(inputs.us_futures_observed_at.as_deref());
    let vix_exclusion = staleness_reason(
        inputs.vix_observed_at.as_deref(),
        now_us,
        FEAR_GREED_LEVEL_MAX_AGE_H,
    );
    let gdr_exclusion = change_exclusion(inputs.gdr_observed_at.as_deref());
    let components = vec![
        change_component(
            ("night_futures", "KRX 야간선물 등락"),
            inputs.night_futures_pct,
            (
                "코스피200 야간선물 등락률",
                "야간선물 시세 미확보(세션 밖 또는 조회 실패).",
            ),
            inputs.night_futures_observed_at,
            futures_exclusion,
        ),
        change_component(
            ("tokenized_perp", "토큰화 perp 평균(정규장 종가 대비)"),
            mean(&inputs.tokenized_pcts),
            (
                "삼성전자·SK하이닉스 등 perp 원화환산가의 정규장 종가 대비 평균",
                "토큰화 perp 등락 산출 불가(시세·종가·환율 중 결손 또는 종가 낡음).",
            ),
            inputs.tokenized_observed_at,
            tokenized_exclusion,
        ),
        change_component(
            ("us_futures", "미국 지수선물 평균(ES·NQ)"),
            mean(&inputs.us_futures_pcts),
            (
                "ES/NQ 전일종가 대비 등락 평균",
                "미국 지수선물 시세 미확보.",
            ),
            inputs.us_futures_observed_at,
            us_exclusion,
        ),
        vix_component(inputs.vix_level, inputs.vix_observed_at, vix_exclusion),
        change_component(
            ("gdr", "GDR 등락(정규장 종가 대비)"),
            mean(&inputs.gdr_pcts),
            (
                "런던 GDR 원화환산가의 정규장 종가 대비 등락",
                "GDR 등락 산출 불가(시세·종가·환율 중 결손 또는 종가 낡음).",
            ),
            inputs.gdr_observed_at,
            gdr_exclusion,
        ),
    ];
    let scores: Vec<f64> = components.iter().filter_map(|c| c.score).collect();
    if scores.is_empty() {
        return Gauge {
            score: None,
            label: UNKNOWN_LABEL,
            available_count: 0,
            components,
            blank_reason: Some(NO_INGREDIENT),
        };
    }
    let score = py_round(py_sum(scores.iter().copied()) / scores.len() as f64, 1);
    Gauge {
        score: Some(score),
        label: fear_greed_label(score),
        available_count: scores.len(),
        components,
        blank_reason: None,
    }
}

// ── the section ───────────────────────────────────────────────────────────────────────

/// `_night_quote_row(quote, price_key=...)`.
fn quote_row(quote: &NightQuote, perp: bool) -> Value {
    let (usd_key, krw_key) = if perp {
        ("perp_usd", "perp_krw")
    } else {
        ("gdr_usd", "gdr_krw")
    };
    let source_type = if perp {
        "EQUITY_PERPETUAL_PROXY"
    } else {
        "DEPOSITARY_RECEIPT"
    };
    let shareholder_rights = if perp { json!(false) } else { Value::Null };
    let disclaimer = perp.then_some(PERP_DISCLAIMER);
    json!({
        "symbol": quote.symbol,
        "name": quote.name,
        "venue": quote.venue,
        usd_key: float_value(quote.price_usd),
        krw_key: float_value(quote.price_krw),
        "close_krw": float_value(quote.close_krw),
        "close_date": quote.close_date,
        "change_pct": float_value(quote.change_pct),
        "cross_venue_diff_pct": float_value(quote.cross_venue_diff_pct),
        "fetched_at": quote.fetched_at_utc,
        "status": quote.status,
        "blank_reason": quote.blank_reason,
        "source_type": source_type,
        "shareholder_rights": shareholder_rights,
        "disclaimer": disclaimer,
    })
}

/// `_night_futures_row`.
fn futures_row(quote: &FuturesQuote) -> Value {
    json!({
        "contract_code": quote.contract_code,
        "contract_name": quote.contract_name,
        "market_div": quote.market_div,
        "price": float_value(Some(quote.price)),
        "base_price": float_value(quote.base_price),
        "change": float_value(quote.change),
        "change_pct": float_value(quote.change_pct),
        "change_basis": quote.change_basis,
        "last_trade_date": quote.last_trade_date,
        "session_state": quote.session_state,
        "observed_at_utc": quote.observed_at_utc,
    })
}

/// `_fear_greed_section`: every ingredient, available or not, with its own time.
fn gauge_section(gauge: &Gauge) -> Value {
    let components: Vec<Value> = gauge
        .components
        .iter()
        .map(|c| {
            json!({
                "key": c.key,
                "label": c.label,
                "value": float_value(c.value),
                "unit": c.unit,
                "score": float_value(c.score),
                "available": c.available,
                "detail": c.detail,
                "observed_at_utc": c.observed_at_utc,
            })
        })
        .collect();
    json!({
        "score": float_value(gauge.score),
        "label": gauge.label,
        "available_count": gauge.available_count,
        "component_count": gauge.components.len(),
        "components": components,
        "blank_reason": gauge.blank_reason,
    })
}

/// `_kr_night_section`.
fn section(snapshot: &Snapshot) -> Value {
    let tokenized: Vec<Value> = snapshot
        .tokenized
        .iter()
        .map(|quote| quote_row(quote, true))
        .collect();
    let gdr: Vec<Value> = snapshot
        .gdr
        .iter()
        .map(|quote| quote_row(quote, false))
        .collect();
    let priced = snapshot
        .tokenized
        .iter()
        .chain(&snapshot.gdr)
        .any(|quote| quote.change_pct.is_some());
    let has_any = priced || snapshot.night_futures.is_some();
    let status = if has_any { "OBSERVED" } else { "EMPTY" };
    let night_futures = match &snapshot.night_futures {
        Some(quote) => futures_row(quote),
        None => json!({"blank_reason": snapshot.night_futures_blank_reason}),
    };
    let index_perp = snapshot
        .index_perp
        .as_ref()
        .map_or(Value::Null, futures_row);
    json!({
        "schema": NIGHT_MARKET_SCHEMA,
        "status": status,
        "tokenized": tokenized,
        "gdr": gdr,
        "night_futures": night_futures,
        "index_perp": index_perp,
        "fear_greed": gauge_section(&snapshot.fear_greed),
        "usdkrw": float_value(snapshot.usdkrw),
        "usdkrw_blank_reason": snapshot.usdkrw_blank_reason,
        "source": SOURCE,
        "fetched_at_utc": snapshot.as_of,
        "as_of": snapshot.as_of,
        "blank_reason": (!has_any).then_some(ALL_SOURCES_MISSING),
    })
}

/// `live_axes._kr_night_blank(reason, status=...)`: the honest empty section (the same value as
/// the desk projection's own blank).
pub fn kr_night_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": NIGHT_MARKET_SCHEMA,
        "status": status,
        "tokenized": [],
        "gdr": [],
        "night_futures": {"blank_reason": reason},
        "index_perp": null,
        "fear_greed": {"score": null, "label": UNKNOWN_LABEL, "available_count": 0,
                       "component_count": 0, "components": [], "blank_reason": reason},
        "usdkrw": null,
        "usdkrw_blank_reason": reason,
        "source": SOURCE,
        "fetched_at_utc": null,
        "as_of": null,
        "blank_reason": reason,
    })
}

/// `live_axes._us_futures_change_marks`: the ES/NQ changes of a `us_futures` section (this run's
/// or the stored one — no refetch) and their representative time, the oldest contributing one
/// (a row's `market_time_utc`, else the section's `fetched_at_utc`); `None` when any is missing
/// or unreadable, so the gauge excludes that ingredient.
pub fn us_futures_change_marks(futures_section: Option<&Value>) -> (Vec<f64>, Option<String>) {
    let Some(Value::Object(section)) = futures_section else {
        return (Vec::new(), None);
    };
    let section_at = section.get("fetched_at_utc");
    let rows = match section.get("rows") {
        Some(Value::Array(rows)) => rows.as_slice(),
        _ => &[],
    };
    let mut pcts = Vec::new();
    let mut times: Vec<Option<&str>> = Vec::new();
    // A truthy time that is not text: Python's `.replace` raises there (see the report); here
    // the time is unknown, the fail-closed direction.
    let mut unreadable = false;
    for row in rows {
        let Value::Object(row) = row else {
            continue;
        };
        let Some(pct) = finite(row.get("change_pct")) else {
            continue;
        };
        pcts.push(pct);
        let time = match row.get("market_time_utc") {
            Some(own) if truthy(own) => Some(own),
            _ => section_at,
        };
        match time {
            Some(Value::String(text)) => times.push(Some(text.as_str())),
            Some(other) if truthy(other) => unreadable = true,
            _ => times.push(None),
        }
    }
    let observed_at = if unreadable {
        None
    } else {
        oldest_observed_iso(times)
    };
    (pcts, observed_at)
}

/// `live_axes._kr_night_live` in a one-shot run (no process cache, a fresh provider): the
/// tokenized perps, the GDR, the night future, the offshore index perp and the fear/greed
/// gauge (module doc). `us_futures_pcts` / `us_futures_observed_at` are
/// [`us_futures_change_marks`] of the run's `us_futures` value.
pub async fn kr_night_live<H: PublicJson, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    us_futures_pcts: &[f64],
    us_futures_observed_at: Option<&str>,
) -> Value {
    let now = ctx.now();
    let now_iso = ctx.now_iso();
    let binance = binance_marks(&ctx.http).await;
    let hyperliquid = hyperliquid_marks(ctx).await;
    let yahoo = yahoo_quotes(&ctx.http).await;

    let usdkrw = yahoo_price(&yahoo, USDKRW_YAHOO_SYMBOL);
    let usdkrw_blank_reason = if usdkrw.is_some_and(|rate| rate != 0.0) {
        None
    } else {
        Some(FX_MISSING)
    };
    let vix = yahoo_price(&yahoo, VIX_YAHOO_SYMBOL);
    let vix_observed_at = vix.and_then(|_| yahoo_time(&yahoo, VIX_YAHOO_SYMBOL));

    let closes = regular_closes(ctx, now).await;
    let tokenized = flag_non_finite(tokenized_rows(&binance, &hyperliquid, &closes, usdkrw));
    let gdr = flag_non_finite(gdr_rows(&yahoo, &closes, usdkrw));
    let (night_futures, night_futures_blank_reason) = fetch_night_futures(ctx, now).await;

    let priced_times = |rows: &[NightQuote]| {
        oldest_observed_iso(
            rows.iter()
                .filter(|row| row.change_pct.is_some())
                .map(|row| row.fetched_at_utc.as_deref()),
        )
    };
    let fear_greed = compose_fear_greed(
        GaugeInputs {
            night_futures_pct: night_futures.as_ref().and_then(|quote| quote.change_pct),
            tokenized_pcts: tokenized.iter().filter_map(|row| row.change_pct).collect(),
            us_futures_pcts: us_futures_pcts.to_vec(),
            vix_level: vix,
            gdr_pcts: gdr.iter().filter_map(|row| row.change_pct).collect(),
            night_futures_observed_at: night_futures
                .as_ref()
                .map(|quote| quote.observed_at_utc.clone()),
            // The gate reads the session now, not the quote's stamp.
            night_futures_session: night_session_state(now),
            tokenized_observed_at: priced_times(&tokenized),
            us_futures_observed_at: us_futures_observed_at.map(str::to_owned),
            vix_observed_at,
            gdr_observed_at: priced_times(&gdr),
        },
        now.timestamp_micros(),
    );
    section(&Snapshot {
        index_perp: index_perp(&hyperliquid, &ctx.now_iso()),
        tokenized,
        gdr,
        night_futures,
        night_futures_blank_reason,
        fear_greed,
        usdkrw: usdkrw.map(|rate| py_round(rate, 2)),
        usdkrw_blank_reason,
        as_of: now_iso,
    })
}

/// Every expectation below is the Python axis' output on the same recorded answers and the same
/// lake documents (`live_axes._kr_night_live` with `httpx` answering by URL, a scripted quote
/// client, `tests.unit._analysis_lake` writing the lake, `utc_now` frozen) — harness
/// `scratchpad/84/kr_night_live/harness.py`, session 84.
#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::{Value, json};

    use super::super::clock::parse_iso;
    use super::super::testing::{FakeHttp, ScriptedKis, assert_json_eq, context_in};
    use super::super::yahoo::YAHOO_CHART_URL;
    use super::*;

    const WRITTEN_NS: i64 = 1_000_000_000;
    /// Tuesday 2026-10-13 22:00 KST: the night session is open.
    const TUESDAY_NIGHT: &str = "2026-10-13T13:00:00+00:00";
    /// Saturday 2026-10-17 12:00 KST: no night session; the last KR trading day is Friday.
    const SATURDAY_NOON: &str = "2026-10-17T03:00:00+00:00";
    const DISCLAIMER: &str = "현금결제 무기한 파생상품의 마크가격; 원주 소유권·배당·의결권 없음.";
    const BASIS: &str =
        "기준가(futs_sdpr) 대비 — 야간세션은 T+1 거래일 소속이라 전일 종가가 아니다";
    const NO_CREDENTIALS: &str = "KIS quote 자격증명 부재 — KRX 야간선물 조회 불가(모의 서버는 선물 TR 미지원 · quote 전용 prod 앱키 필요).";
    const DAILY_000660: &str = "FHKST03010100|J|000660|20260929|20261013|D|0";
    const NIGHT_A01612: &str = "FHMIF10000000|CM|A01612";

    /// A scratch data root (`state`, `observe`, the lake beside them), removed afterwards.
    struct Temp(PathBuf);

    impl Temp {
        fn new(tag: &str) -> Temp {
            let dir = std::env::temp_dir().join(format!(
                "stock-host-desk-night-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            std::fs::create_dir_all(&dir).expect("a scratch root");
            Temp(dir)
        }

        fn dirs(&self) -> (PathBuf, PathBuf) {
            (self.0.join("state"), self.0.join("observe"))
        }

        fn observe(&self) -> PathBuf {
            self.0.join("observe")
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `base` with `fields` laid over it.
    fn with(mut base: Value, fields: Value) -> Value {
        if let (Some(map), Value::Object(fields)) = (base.as_object_mut(), fields) {
            map.extend(fields);
        }
        base
    }

    /// `tests.unit._analysis_lake.store_raw_chart(observe, "KR", symbol, "1d", body)`.
    fn store_chart(observe: &Path, symbol: &str, body: Value) {
        let document = with(
            json!({"schema_version": "chart_series.v1", "market": "KR", "symbol": symbol,
                   "interval": "1d", "bars": []}),
            body,
        );
        let lake = analysis_lake_dir(observe);
        let row = stock_analysis::charts::series_row(
            document.to_string(),
            "producer:test".into(),
            None,
            None,
            WRITTEN_NS,
        )
        .expect("a chart_series.v1 document");
        stock_analysis::charts::put_series(&lake, vec![row.clone()], WRITTEN_NS)
            .expect("the bar set stored");
        stock_analysis::charts::put_latest(
            &lake,
            vec![stock_analysis::charts::latest_of(&row, WRITTEN_NS)],
            WRITTEN_NS,
        )
        .expect("the pointer moved");
    }

    /// `tests.unit._analysis_lake.store_raw_analysis(observe, "KR", symbol, body)`.
    fn store_analysis(observe: &Path, symbol: &str, body: Value) {
        let document = with(
            json!({"schema_version": "company_analysis.v1", "revision": "company_analysis:test",
                   "identity": {"market": "KR", "symbol": symbol}}),
            body,
        );
        let report = stock_analysis::deep::put(
            &analysis_lake_dir(observe),
            "KR",
            vec![document.to_string()],
            "test",
            WRITTEN_NS,
        )
        .expect("the analysis stored");
        assert!(report.refused.is_empty(), "{:?}", report.refused);
    }

    fn bar(date: &str, open: f64, high: f64, low: f64, close: f64, volume: f64) -> Value {
        json!({"date": date, "open": open, "high": high, "low": low, "close": close,
               "volume": volume})
    }

    /// The happy lake: 005930's chart is current, 000660's is three weeks old, 005380 has only
    /// an analysis (and 005930's analysis loses to its chart).
    fn happy_lake(observe: &Path) {
        store_chart(
            observe,
            "005930",
            json!({"bar_set_id": "bars_00000000000000000000a930",
                   "as_of": "2026-10-13T06:40:00+00:00", "source": "kis_daily",
                   "bars": [bar("2026-10-12", 255_000.0, 259_000.0, 254_000.0, 258_000.0, 21_000_000.0),
                            bar("2026-10-13", 258_500.0, 263_000.0, 257_500.0, 262_500.0, 23_512_000.0)]}),
        );
        store_chart(
            observe,
            "000660",
            json!({"bar_set_id": "bars_00000000000000000000a660",
                   "as_of": "2026-09-25T06:40:00+00:00", "source": "kis_daily",
                   "bars": [bar("2026-09-24", 1_400_000.0, 1_430_000.0, 1_395_000.0, 1_410_000.0, 3_100_000.0),
                            bar("2026-09-25", 1_410_000.0, 1_428_000.0, 1_405_000.0, 1_422_000.0, 2_900_000.0)]}),
        );
        store_analysis(
            observe,
            "005380",
            json!({"analysis_id": "analysis_000000000000000000005380",
                   "pit_cutoff": "2026-10-13T06:40:00+00:00",
                   "market_snapshot": {"price": 365_000.0,
                                       "price_as_of": "2026-10-13T06:35:12+00:00"}}),
        );
        store_analysis(
            observe,
            "005930",
            json!({"analysis_id": "analysis_000000000000000000005930",
                   "pit_cutoff": "2026-10-13T06:40:00+00:00",
                   "market_snapshot": {"price": 999.0,
                                       "price_as_of": "2026-10-13T06:35:12+00:00"}}),
        );
    }

    /// Binance `premiumIndex` answers (the seam answers a URL whatever its query, so every
    /// symbol's call gets the three rows — the parser takes a list as it takes one row).
    fn binance() -> Value {
        json!([
            {"symbol": "SAMSUNGUSDT", "markPrice": "162.97020014", "indexPrice": "163.15339306",
             "estimatedSettlePrice": "163.09102796", "lastFundingRate": "0.00000000",
             "interestRate": "0.00000000", "nextFundingTime": 1_791_907_200_000_i64,
             "time": 1_791_896_386_143_i64},
            {"symbol": "SKHYNIXUSDT", "markPrice": "1081.21306182", "indexPrice": "1082.82799478",
             "estimatedSettlePrice": "1082.87199658", "lastFundingRate": "-0.00000007",
             "interestRate": "0.00000000", "nextFundingTime": 1_791_907_200_000_i64,
             "time": 1_791_896_387_512_i64},
            {"symbol": "HYUNDAIUSDT", "markPrice": "256.13681915", "indexPrice": "256.13681915",
             "estimatedSettlePrice": "256.12730991", "lastFundingRate": "0.00000000",
             "interestRate": "0.00000000", "nextFundingTime": 1_791_907_200_000_i64,
             "time": 1_791_896_387_144_i64}
        ])
    }

    /// Hyperliquid `metaAndAssetCtxs` on the `xyz` dex (the 2026-08-02 recorded rows plus
    /// `xyz:HYUNDAI`).
    fn hyperliquid() -> Value {
        json!([
            {"universe": [
                {"szDecimals": 4, "name": "xyz:XYZ100", "maxLeverage": 30},
                {"szDecimals": 3, "name": "xyz:SKHX", "maxLeverage": 20},
                {"szDecimals": 3, "name": "xyz:SMSN", "maxLeverage": 20},
                {"szDecimals": 2, "name": "xyz:KR200", "maxLeverage": 20},
                {"szDecimals": 2, "name": "xyz:HYUNDAI", "maxLeverage": 10}
            ]},
            [
                {"funding": "0.0", "prevDayPx": "1.0", "markPx": "1.0", "midPx": "1.0"},
                {"funding": "-0.0000041825", "openInterest": "327264.618", "prevDayPx": "1122.1",
                 "dayNtlVlm": "106371118.9848000109", "premium": "-0.0020397162",
                 "oraclePx": "1085.2", "markPx": "1083.9", "midPx": "1083.05",
                 "impactPxs": ["1082.814", "1083.159"], "dayBaseVlm": "97071.4549999999"},
                {"funding": "0.00000625", "openInterest": "406721.0140000001",
                 "prevDayPx": "170.74", "dayNtlVlm": "20474058.6526699886",
                 "premium": "-0.0014127576", "oraclePx": "163.51", "markPx": "163.44",
                 "midPx": "163.29", "impactPxs": ["163.247", "163.311"],
                 "dayBaseVlm": "123737.7720000001"},
                {"funding": "0.0000243796", "openInterest": "1258.1832", "prevDayPx": "995.38",
                 "dayNtlVlm": "216154.341721", "premium": "-0.0022798982", "oraclePx": "982.5",
                 "markPx": "982.5", "midPx": "980.23", "impactPxs": ["976.23", "984.29"],
                 "dayBaseVlm": "220.2882"},
                {"funding": "0.0000125", "openInterest": "5120.4", "prevDayPx": "254.9",
                 "markPx": "256.1", "midPx": "256.05"}
            ]
        ])
    }

    fn yahoo_chart(meta: Value) -> Value {
        json!({"chart": {"result": [{"meta": meta, "timestamp": [],
                                     "indicators": {"quote": [{}]}}],
                         "error": null}})
    }

    fn hyperliquid_key() -> (String, String) {
        (
            HYPERLIQUID_INFO_URL.to_owned(),
            json!({"type": "metaAndAssetCtxs", "dex": "xyz"}).to_string(),
        )
    }

    /// Every keyless source answering.
    fn http_answering() -> FakeHttp {
        let mut http = FakeHttp::default();
        http.answers
            .insert(BINANCE_PREMIUM_INDEX_URL.to_owned(), Ok(binance()));
        http.answers.insert(
            format!("{YAHOO_CHART_URL}KRW=X"),
            Ok(yahoo_chart(json!({"currency": "KRW", "symbol": "KRW=X",
                       "regularMarketPrice": 1426.719970703125, "chartPreviousClose": 1421.5,
                       "regularMarketTime": 1_791_896_280}))),
        );
        http.answers.insert(
            format!("{YAHOO_CHART_URL}^VIX"),
            Ok(yahoo_chart(
                json!({"currency": "USD", "symbol": "^VIX", "regularMarketPrice": 15.99,
                       "chartPreviousClose": 16.42, "regularMarketTime": 1_791_836_100}),
            )),
        );
        http.answers.insert(
            format!("{YAHOO_CHART_URL}SMSN.IL"),
            Ok(yahoo_chart(
                json!({"currency": "USD", "symbol": "SMSN.IL", "regularMarketPrice": 4188.0,
                       "chartPreviousClose": 4112.0, "regularMarketTime": 1_791_896_100}),
            )),
        );
        http.posts.insert(hyperliquid_key(), Ok(hyperliquid()));
        http
    }

    /// `FHMIF10000000` `CM` `A01612` — the 2026-08-02 recorded `output1` (31 fields) re-dated to
    /// the December contract.
    fn kis_night_output1() -> Value {
        json!({
            "hts_kor_isnm": "F 202612", "futs_prpr": "978.40", "futs_prdy_vrss": "-52.25",
            "prdy_vrss_sign": "5", "futs_prdy_clpr": "937.00", "futs_prdy_ctrt": "-5.07",
            "acml_vol": "43403", "acml_tr_pbmn": "10947780700", "hts_otst_stpl_qty": "169240",
            "otst_stpl_qty_icdc": "508", "futs_oprc": "1040.65", "futs_hgpr": "1042.65",
            "futs_lwpr": "974.20", "futs_mxpr": "1113.10", "futs_llam": "948.20", "basis": "-0.67",
            "futs_sdpr": "1030.65", "hts_thpr": "1046.14", "dprt": "-6.48",
            "crbr_aply_mxpr": "0.00", "crbr_aply_llam": "0.00", "futs_last_tr_date": "20261210",
            "hts_rmnn_dynu": "58", "futs_lstn_medm_hgpr": "1533.20",
            "futs_lstn_medm_lwpr": "474.65", "delta_val": "1.0000", "gama": "0.0000",
            "theta": "0.0000", "vega": "0.0000", "rho": "0.0000", "mrkt_basis": "-68.41"
        })
    }

    fn kis_night() -> Value {
        json!({
            "rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다.",
            "output1": kis_night_output1(),
            "output2": {"bstp_cls_code": "0001", "hts_kor_isnm": "종합",
                        "bstp_nmix_prpr": "6595.45", "prdy_vrss_sign": "2",
                        "bstp_nmix_prdy_vrss": "1001.89", "bstp_nmix_prdy_ctrt": "17.91"},
            "output3": {"bstp_cls_code": "2001", "hts_kor_isnm": "KOSPI200",
                        "bstp_nmix_prpr": "1046.81", "prdy_vrss_sign": "2",
                        "bstp_nmix_prdy_vrss": "174.32", "bstp_nmix_prdy_ctrt": "19.98"}
        })
    }

    fn daily_row(date: &str, prices: [&str; 4], volume: &str) -> Value {
        let [close, open, high, low] = prices;
        json!({"stck_bsop_date": date, "stck_clpr": close, "stck_oprc": open,
               "stck_hgpr": high, "stck_lwpr": low, "acml_vol": volume,
               "acml_tr_pbmn": "1000000000", "flng_cls_code": "00", "prtt_rate": "0.00",
               "mod_yn": "N", "prdy_vrss_sign": "2", "prdy_vrss": "0", "revl_issu_reas": ""})
    }

    /// 000660's daily page: newest first, the oldest row's low unusable.
    fn kis_daily_000660() -> Value {
        json!({
            "rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다.",
            "output1": {"hts_kor_isnm": "SK하이닉스", "stck_shrn_iscd": "000660",
                        "stck_prpr": "1718000"},
            "output2": [
                daily_row("20261013", ["1718000", "1700000", "1725000", "1690000"], "2512340"),
                daily_row("20261012", ["1700000", "1690000", "1705000", "1680000"], "2210000"),
                daily_row("20261008", ["1650000", "1640000", "1660000", "0"], "1980000")
            ]
        })
    }

    fn kis_daily_005380() -> Value {
        json!({
            "rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다.",
            "output1": {"hts_kor_isnm": "현대차", "stck_shrn_iscd": "005380",
                        "stck_prpr": "366000"},
            "output2": [
                daily_row("20261016", ["366000", "362000", "367500", "361000"], "812340"),
                daily_row("20261015", ["362500", "360000", "364000", "358500"], "790000")
            ]
        })
    }

    /// `yahoo::us_futures_live` output.
    fn us_futures() -> Value {
        json!({
            "rows": [
                {"symbol": "ES=F", "label": "S&P500 선물", "current": 6712.25,
                 "prev_close": 6689.5, "change_pct": 0.34,
                 "market_time_utc": "2026-10-13T12:59:00+00:00"},
                {"symbol": "NQ=F", "label": "나스닥100 선물", "current": 24901.75,
                 "prev_close": 24811.125, "change_pct": 0.37,
                 "market_time_utc": "2026-10-13T12:59:30+00:00"}
            ],
            "fetched_at_utc": "2026-10-13T12:59:41+00:00",
            "source": "yahoo",
            "blank_reason": null
        })
    }

    fn kis_with(answers: &[(&str, Value)]) -> ScriptedKis {
        let mut kis = ScriptedKis::default();
        for (key, body) in answers {
            kis.answers.insert((*key).to_owned(), body.clone());
        }
        kis
    }

    fn calls(log: &std::sync::Arc<std::sync::Mutex<Vec<String>>>) -> Vec<String> {
        log.lock().map(|calls| calls.clone()).unwrap_or_default()
    }

    /// The three Binance calls, the Hyperliquid POST and the Yahoo reads made (Python's log:
    /// `POST https://api.hyperliquid.xyz/info {"dex":"xyz","type":"metaAndAssetCtxs"}`).
    fn keyless_calls(yahoo: &[&str]) -> Vec<String> {
        let (url, body) = hyperliquid_key();
        let mut out = vec![
            format!("GET {BINANCE_PREMIUM_INDEX_URL}?symbol=SAMSUNGUSDT"),
            format!("GET {BINANCE_PREMIUM_INDEX_URL}?symbol=SKHYNIXUSDT"),
            format!("GET {BINANCE_PREMIUM_INDEX_URL}?symbol=HYUNDAIUSDT"),
            format!("POST {url} {body}"),
        ];
        out.extend(
            yahoo
                .iter()
                .map(|symbol| format!("GET {YAHOO_CHART_URL}{symbol}?interval=1m&range=1d")),
        );
        out
    }

    /// A perp row's fixed tail (`_night_quote_row(price_key="perp")`).
    fn perp_row(fields: Value) -> Value {
        with(
            fields,
            json!({"source_type": "EQUITY_PERPETUAL_PROXY", "shareholder_rights": false,
                   "disclaimer": DISCLAIMER}),
        )
    }

    /// A GDR row's fixed tail (`_night_quote_row(price_key="gdr")`).
    fn gdr_row(fields: Value) -> Value {
        with(
            fields,
            json!({"cross_venue_diff_pct": null, "source_type": "DEPOSITARY_RECEIPT",
                   "shareholder_rights": null, "disclaimer": null}),
        )
    }

    fn index_perp_row(observed: &str) -> Value {
        json!({"contract_code": "xyz:KR200", "contract_name": "KOSPI200 perp(Hyperliquid xyz · 역외)",
               "market_div": "hyperliquid", "price": 982.5, "base_price": 995.38,
               "change": -12.88, "change_pct": -1.29, "change_basis": "24시간 전 대비(prevDayPx)",
               "last_trade_date": null, "session_state": "OPEN", "observed_at_utc": observed})
    }

    fn night_futures_row(session: &str, observed: &str) -> Value {
        json!({"contract_code": "A01612", "contract_name": "F 202612", "market_div": "CM",
               "price": 978.4, "base_price": 1030.65, "change": -52.25, "change_pct": -5.07,
               "change_basis": BASIS, "last_trade_date": "20261210", "session_state": session,
               "observed_at_utc": observed})
    }

    /// The Python section of the run where every sub-axis answered (`happy`).
    fn happy_section() -> Value {
        json!({
            "schema": "kr_night_live.v1",
            "status": "OBSERVED",
            "tokenized": [
                perp_row(json!({"symbol": "005930", "name": "삼성전자", "venue": "binance",
                    "perp_usd": 162.9702, "perp_krw": 232_512.8, "close_krw": 262_500.0,
                    "close_date": "2026-10-13", "change_pct": -11.42, "cross_venue_diff_pct": 0.288,
                    "fetched_at": "2026-10-13T12:59:46.143000+00:00", "status": "OK",
                    "blank_reason": null})),
                perp_row(json!({"symbol": "000660", "name": "SK하이닉스", "venue": "binance",
                    "perp_usd": 1081.2131, "perp_krw": 1_542_588.3, "close_krw": 1_718_000.0,
                    "close_date": "2026-10-13", "change_pct": -10.21, "cross_venue_diff_pct": 0.249,
                    "fetched_at": "2026-10-13T12:59:47.512000+00:00", "status": "OK",
                    "blank_reason": null})),
                perp_row(json!({"symbol": "005380", "name": "현대차", "venue": "binance",
                    "perp_usd": 256.1368, "perp_krw": 365_435.5, "close_krw": 365_000.0,
                    "close_date": "2026-10-13", "change_pct": 0.12, "cross_venue_diff_pct": -0.014,
                    "fetched_at": "2026-10-13T12:59:47.144000+00:00", "status": "OK",
                    "blank_reason": null}))
            ],
            "gdr": [
                gdr_row(json!({"symbol": "005930", "name": "삼성전자 GDR", "venue": "lse_iob",
                    "gdr_usd": 4188.0, "gdr_krw": 239_004.1, "close_krw": 262_500.0,
                    "close_date": "2026-10-13", "change_pct": -8.95,
                    "fetched_at": "2026-10-13T12:55:00+00:00", "status": "OK",
                    "blank_reason": null}))
            ],
            "night_futures": night_futures_row("OPEN", TUESDAY_NIGHT),
            "index_perp": index_perp_row(TUESDAY_NIGHT),
            "fear_greed": {
                "score": 25.2, "label": "위축", "available_count": 5, "component_count": 5,
                "components": [
                    {"key": "night_futures", "label": "KRX 야간선물 등락", "value": -5.07,
                     "unit": "pct", "score": 0.0, "available": true,
                     "detail": "코스피200 야간선물 등락률 (±3% → 0~100 선형·클램프)",
                     "observed_at_utc": "2026-10-13T13:00:00+00:00"},
                    {"key": "tokenized_perp", "label": "토큰화 perp 평균(정규장 종가 대비)",
                     "value": -7.17, "unit": "pct", "score": 0.0, "available": true,
                     "detail": "삼성전자·SK하이닉스 등 perp 원화환산가의 정규장 종가 대비 평균 (±3% → 0~100 선형·클램프)",
                     "observed_at_utc": "2026-10-13T12:59:46.143000+00:00"},
                    {"key": "us_futures", "label": "미국 지수선물 평균(ES·NQ)", "value": 0.355,
                     "unit": "pct", "score": 55.9, "available": true,
                     "detail": "ES/NQ 전일종가 대비 등락 평균 (±3% → 0~100 선형·클램프)",
                     "observed_at_utc": "2026-10-13T12:59:00+00:00"},
                    {"key": "vix", "label": "VIX 수준", "value": 15.99, "unit": "point",
                     "score": 70.0, "available": true,
                     "detail": "VIX 12→90 · 15→75 · 20→50 · 25→35 · 30→20 선형보간(역방향·클램프)",
                     "observed_at_utc": "2026-10-12T20:15:00+00:00"},
                    {"key": "gdr", "label": "GDR 등락(정규장 종가 대비)", "value": -8.95,
                     "unit": "pct", "score": 0.0, "available": true,
                     "detail": "런던 GDR 원화환산가의 정규장 종가 대비 등락 (±3% → 0~100 선형·클램프)",
                     "observed_at_utc": "2026-10-13T12:55:00+00:00"}
                ],
                "blank_reason": null
            },
            "usdkrw": 1426.72,
            "usdkrw_blank_reason": null,
            "source": "binance+hyperliquid+yahoo+kis",
            "fetched_at_utc": "2026-10-13T13:00:00+00:00",
            "as_of": "2026-10-13T13:00:00+00:00",
            "blank_reason": null
        })
    }

    /// The Python section without a KIS client (`no_kis`): 000660's close stays three weeks old
    /// (no refetch), the night future is blank — the rest is the happy section.
    fn no_kis_section() -> Value {
        let mut section = happy_section();
        section["tokenized"][1] = perp_row(json!({"symbol": "000660", "name": "SK하이닉스",
            "venue": "binance", "perp_usd": 1081.2131, "perp_krw": 1_542_588.3,
            "close_krw": 1_422_000.0, "close_date": "2026-09-25", "change_pct": null,
            "cross_venue_diff_pct": 0.249, "fetched_at": "2026-10-13T12:59:47.512000+00:00",
            "status": "STALE_LOCAL_CLOSE",
            "blank_reason": "000660 정규장 종가가 낡음(보유 2026-09-25 < 기대 최종 거래일 2026-10-13 · KIS 재확인 실패/보류) — 낡은 분모로 등락%를 만들지 않는다."}));
        section["night_futures"] = json!({"blank_reason": NO_CREDENTIALS});
        section["fear_greed"]["score"] = json!(31.5);
        section["fear_greed"]["available_count"] = json!(4);
        section["fear_greed"]["components"][0] = json!({"key": "night_futures",
            "label": "KRX 야간선물 등락", "value": null, "unit": "pct", "score": null,
            "available": false, "detail": "야간선물 시세 미확보(세션 밖 또는 조회 실패).",
            "observed_at_utc": null});
        section["fear_greed"]["components"][1]["value"] = json!(-5.65);
        section
    }

    /// Every sub-axis answered: the perps (Binance with the Hyperliquid cross check), the GDR,
    /// the night future (session open), the index perp, all five gauge ingredients; 000660's
    /// stale chart close refetched from the KIS daily chart, 005930's current one not.
    #[tokio::test]
    async fn every_night_source_answering_reads_as_python() {
        let temp = Temp::new("happy");
        happy_lake(&temp.observe());
        let http = http_answering();
        let http_log = http.calls.clone();
        let kis = kis_with(&[
            (NIGHT_A01612, kis_night()),
            (DAILY_000660, kis_daily_000660()),
        ]);
        let kis_log = kis.calls.clone();
        let mut ctx = context_in(http, Ok(kis), temp.dirs(), TUESDAY_NIGHT);
        let (pcts, at) = us_futures_change_marks(Some(&us_futures()));
        assert_eq!(pcts, vec![0.34, 0.37]);
        assert_eq!(at.as_deref(), Some("2026-10-13T12:59:00+00:00"));
        let section = kr_night_live(&mut ctx, &pcts, at.as_deref()).await;
        assert_json_eq(&section, &happy_section());
        assert_eq!(
            calls(&http_log),
            keyless_calls(&["KRW=X", "^VIX", "SMSN.IL"])
        );
        assert_eq!(calls(&kis_log), vec![DAILY_000660, NIGHT_A01612]);
    }

    /// No KIS client: the keyless axes live; the night future says why it is blank and the stale
    /// close is published stale (Python's exact sentences).
    #[tokio::test]
    async fn without_kis_the_keyless_axes_still_answer() {
        let temp = Temp::new("nokis");
        happy_lake(&temp.observe());
        let http = http_answering();
        let http_log = http.calls.clone();
        let mut ctx = context_in(
            http,
            Err("KIS quote credentials absent".into()),
            temp.dirs(),
            TUESDAY_NIGHT,
        );
        let (pcts, at) = us_futures_change_marks(Some(&us_futures()));
        let section = kr_night_live(&mut ctx, &pcts, at.as_deref()).await;
        assert_json_eq(&section, &no_kis_section());
        assert_eq!(
            calls(&http_log),
            keyless_calls(&["KRW=X", "^VIX", "SMSN.IL"])
        );
    }

    /// A KIS client refusing every call: the night future names the contract it asked for, the
    /// stale close stays stale (its refetch failed); the rest is the no-KIS section.
    #[tokio::test]
    async fn kis_refusing_every_call_names_the_contract() {
        let temp = Temp::new("refused");
        happy_lake(&temp.observe());
        let kis = ScriptedKis::default();
        let kis_log = kis.calls.clone();
        let mut ctx = context_in(http_answering(), Ok(kis), temp.dirs(), TUESDAY_NIGHT);
        let (pcts, at) = us_futures_change_marks(Some(&us_futures()));
        let section = kr_night_live(&mut ctx, &pcts, at.as_deref()).await;
        let mut expected = no_kis_section();
        expected["night_futures"] = json!({"blank_reason": "KRX 야간선물(A01612·202612) 시세 없음 — 응답 공백이거나 요청 계약과 신원 불일치. 지수값으로 대체하지 않는다."});
        assert_json_eq(&section, &expected);
        assert_eq!(calls(&kis_log), vec![DAILY_000660, NIGHT_A01612]);
    }

    /// Saturday noon, Binance timing out and Yahoo's first symbol timing out (the whole Yahoo
    /// read is lost: no USD/KRW, no VIX, no GDR): Hyperliquid carries the perps, every row says
    /// why it has no change, the night future is shown but outside its session, the US futures
    /// are seven hours old — no ingredient is left. Python publishes no exception name here:
    /// every keyless failure is swallowed below the reason sentences.
    #[tokio::test]
    async fn keyless_sources_failing_blank_only_their_rows() {
        let temp = Temp::new("keyless");
        let observe = temp.observe();
        store_chart(
            &observe,
            "005930",
            json!({"bar_set_id": "bars_00000000000000000000b930",
                   "as_of": "2026-10-15T06:40:00+00:00", "source": "kis_daily",
                   "bars": [bar("2026-10-14", 262_000.0, 264_000.0, 260_000.0, 261_000.0, 19_000_000.0),
                            bar("2026-10-15", 261_500.0, 266_000.0, 261_000.0, 265_500.0, 20_500_000.0)]}),
        );
        store_chart(
            &observe,
            "000660",
            json!({"bar_set_id": "bars_00000000000000000000b660",
                   "as_of": "2026-10-16T06:40:00+00:00", "source": "kis_daily",
                   "bars": [bar("2026-10-16", 1_720_000.0, 1_745_000.0, 1_712_000.0, 1_738_000.0, 2_700_000.0)]}),
        );
        let mut http = http_answering();
        http.answers
            .insert(BINANCE_PREMIUM_INDEX_URL.to_owned(), Err("ReadTimeout"));
        http.answers
            .insert(format!("{YAHOO_CHART_URL}KRW=X"), Err("ReadTimeout"));
        let http_log = http.calls.clone();
        let kis = kis_with(&[
            (NIGHT_A01612, kis_night()),
            (
                "FHKST03010100|J|005380|20261003|20261017|D|0",
                kis_daily_005380(),
            ),
        ]);
        let kis_log = kis.calls.clone();
        let mut ctx = context_in(http, Ok(kis), temp.dirs(), SATURDAY_NOON);
        let section =
            kr_night_live(&mut ctx, &[0.12, -0.05], Some("2026-10-16T20:00:00+00:00")).await;
        let expected = json!({
            "schema": "kr_night_live.v1",
            "status": "OBSERVED",
            "tokenized": [
                perp_row(json!({"symbol": "005930", "name": "삼성전자", "venue": "hyperliquid",
                    "perp_usd": 163.44, "perp_krw": null, "close_krw": 265_500.0,
                    "close_date": "2026-10-15", "change_pct": null, "cross_venue_diff_pct": null,
                    "fetched_at": "2026-10-17T03:00:00+00:00", "status": "STALE_LOCAL_CLOSE",
                    "blank_reason": "005930 정규장 종가가 낡음(보유 2026-10-15 < 기대 최종 거래일 2026-10-16 · KIS 재확인 실패/보류) — 낡은 분모로 등락%를 만들지 않는다."})),
                perp_row(json!({"symbol": "000660", "name": "SK하이닉스", "venue": "hyperliquid",
                    "perp_usd": 1083.9, "perp_krw": null, "close_krw": 1_738_000.0,
                    "close_date": "2026-10-16", "change_pct": null, "cross_venue_diff_pct": null,
                    "fetched_at": "2026-10-17T03:00:00+00:00", "status": "NO_FX",
                    "blank_reason": "USD/KRW 환율 미확보 — 원화 환산·등락% 산출 불가."})),
                perp_row(json!({"symbol": "005380", "name": "현대차", "venue": "hyperliquid",
                    "perp_usd": 256.1, "perp_krw": null, "close_krw": 366_000.0,
                    "close_date": "2026-10-16", "change_pct": null, "cross_venue_diff_pct": null,
                    "fetched_at": "2026-10-17T03:00:00+00:00", "status": "NO_FX",
                    "blank_reason": "USD/KRW 환율 미확보 — 원화 환산·등락% 산출 불가."}))
            ],
            "gdr": [
                gdr_row(json!({"symbol": "005930", "name": "삼성전자 GDR", "venue": null,
                    "gdr_usd": null, "gdr_krw": null, "close_krw": null, "close_date": null,
                    "change_pct": null, "fetched_at": null, "status": "NO_QUOTE",
                    "blank_reason": "GDR 시세 없음(SMSN.IL 미응답)."}))
            ],
            "night_futures": night_futures_row("CLOSED", SATURDAY_NOON),
            "index_perp": index_perp_row(SATURDAY_NOON),
            "fear_greed": {
                "score": null, "label": "판정불가", "available_count": 0, "component_count": 5,
                "components": [
                    {"key": "night_futures", "label": "KRX 야간선물 등락", "value": -5.07,
                     "unit": "pct", "score": null, "available": false,
                     "detail": "야간세션 미진행 — 마지막 세션 값이라 재료 제외(시세 표시는 유지).",
                     "observed_at_utc": "2026-10-17T03:00:00+00:00"},
                    {"key": "tokenized_perp", "label": "토큰화 perp 평균(정규장 종가 대비)",
                     "value": null, "unit": "pct", "score": null, "available": false,
                     "detail": "토큰화 perp 등락 산출 불가(시세·종가·환율 중 결손 또는 종가 낡음).",
                     "observed_at_utc": null},
                    {"key": "us_futures", "label": "미국 지수선물 평균(ES·NQ)", "value": 0.035,
                     "unit": "pct", "score": null, "available": false,
                     "detail": "관측 7.0h 전(허용 6h) — 낡은 값이라 재료 제외.",
                     "observed_at_utc": "2026-10-16T20:00:00+00:00"},
                    {"key": "vix", "label": "VIX 수준", "value": null, "unit": "point",
                     "score": null, "available": false, "detail": "VIX 미확보.",
                     "observed_at_utc": null},
                    {"key": "gdr", "label": "GDR 등락(정규장 종가 대비)", "value": null,
                     "unit": "pct", "score": null, "available": false,
                     "detail": "GDR 등락 산출 불가(시세·종가·환율 중 결손 또는 종가 낡음).",
                     "observed_at_utc": null}
                ],
                "blank_reason": "가용 재료 0건 — 점수를 중립(50)으로 강등하지 않는다."
            },
            "usdkrw": null,
            "usdkrw_blank_reason": "USD/KRW(KRW=X) 시세 미확보 — 원화 환산 보류.",
            "source": "binance+hyperliquid+yahoo+kis",
            "fetched_at_utc": "2026-10-17T03:00:00+00:00",
            "as_of": "2026-10-17T03:00:00+00:00",
            "blank_reason": null
        });
        assert_json_eq(&section, &expected);
        assert_eq!(calls(&http_log), keyless_calls(&["KRW=X"]));
        assert_eq!(
            calls(&kis_log),
            vec![
                "FHKST03010100|J|005930|20261003|20261017|D|0",
                "FHKST03010100|J|005380|20261003|20261017|D|0",
                NIGHT_A01612
            ]
        );
    }

    /// Every source down, no KIS, no lake: rows and gauge say why, the section is `EMPTY`.
    #[tokio::test]
    async fn every_source_down_is_the_empty_section() {
        let temp = Temp::new("down");
        let http = FakeHttp::default();
        let http_log = http.calls.clone();
        let mut ctx = context_in(http, Err("none".into()), temp.dirs(), TUESDAY_NIGHT);
        let (pcts, at) = us_futures_change_marks(None);
        let section = kr_night_live(&mut ctx, &pcts, at.as_deref()).await;
        let no_perp = |symbol: &str, name: &str, binance: &str, hyperliquid: &str| {
            perp_row(
                json!({"symbol": symbol, "name": name, "venue": null, "perp_usd": null,
                "perp_krw": null, "close_krw": null, "close_date": null, "change_pct": null,
                "cross_venue_diff_pct": null, "fetched_at": null, "status": "NO_QUOTE",
                "blank_reason": format!("야간 perp 시세 없음({binance}·{hyperliquid} 둘 다 미응답).")}),
            )
        };
        let expected = json!({
            "schema": "kr_night_live.v1",
            "status": "EMPTY",
            "tokenized": [
                no_perp("005930", "삼성전자", "SAMSUNGUSDT", "xyz:SMSN"),
                no_perp("000660", "SK하이닉스", "SKHYNIXUSDT", "xyz:SKHX"),
                no_perp("005380", "현대차", "HYUNDAIUSDT", "xyz:HYUNDAI")
            ],
            "gdr": [
                gdr_row(json!({"symbol": "005930", "name": "삼성전자 GDR", "venue": null,
                    "gdr_usd": null, "gdr_krw": null, "close_krw": null, "close_date": null,
                    "change_pct": null, "fetched_at": null, "status": "NO_QUOTE",
                    "blank_reason": "GDR 시세 없음(SMSN.IL 미응답)."}))
            ],
            "night_futures": {"blank_reason": NO_CREDENTIALS},
            "index_perp": null,
            "fear_greed": {
                "score": null, "label": "판정불가", "available_count": 0, "component_count": 5,
                "components": [
                    {"key": "night_futures", "label": "KRX 야간선물 등락", "value": null,
                     "unit": "pct", "score": null, "available": false,
                     "detail": "야간선물 시세 미확보(세션 밖 또는 조회 실패).",
                     "observed_at_utc": null},
                    {"key": "tokenized_perp", "label": "토큰화 perp 평균(정규장 종가 대비)",
                     "value": null, "unit": "pct", "score": null, "available": false,
                     "detail": "토큰화 perp 등락 산출 불가(시세·종가·환율 중 결손 또는 종가 낡음).",
                     "observed_at_utc": null},
                    {"key": "us_futures", "label": "미국 지수선물 평균(ES·NQ)", "value": null,
                     "unit": "pct", "score": null, "available": false,
                     "detail": "미국 지수선물 시세 미확보.", "observed_at_utc": null},
                    {"key": "vix", "label": "VIX 수준", "value": null, "unit": "point",
                     "score": null, "available": false, "detail": "VIX 미확보.",
                     "observed_at_utc": null},
                    {"key": "gdr", "label": "GDR 등락(정규장 종가 대비)", "value": null,
                     "unit": "pct", "score": null, "available": false,
                     "detail": "GDR 등락 산출 불가(시세·종가·환율 중 결손 또는 종가 낡음).",
                     "observed_at_utc": null}
                ],
                "blank_reason": "가용 재료 0건 — 점수를 중립(50)으로 강등하지 않는다."
            },
            "usdkrw": null,
            "usdkrw_blank_reason": "USD/KRW(KRW=X) 시세 미확보 — 원화 환산 보류.",
            "source": "binance+hyperliquid+yahoo+kis",
            "fetched_at_utc": "2026-10-13T13:00:00+00:00",
            "as_of": "2026-10-13T13:00:00+00:00",
            "blank_reason": "야간 축 전 소스 결손 — 개별 행의 사유를 확인한다."
        });
        assert_json_eq(&section, &expected);
        assert_eq!(calls(&http_log), keyless_calls(&["KRW=X"]));
    }

    /// `fetch_kis_regular_close` on a hostile page: the latest usable trading day wins, its
    /// first row (Python: `[1720000.0, "2026-10-15", "kis_daily_history"]`); an empty or
    /// non-list page is no close; a refused call is the error the snapshot ignores.
    #[tokio::test]
    async fn the_daily_chart_page_reads_as_python() {
        let now = parse_iso(SATURDAY_NOON).expect("an instant");
        let key = "FHKST03010100|J|000660|20261003|20261017|D|0";
        let rows = json!([
            {"stck_bsop_date": "20261013", "stck_clpr": "1718000", "stck_oprc": "1700000",
             "stck_hgpr": "1725000", "stck_lwpr": "1690000", "acml_vol": "2512340"},
            {"stck_bsop_date": "20261016", "stck_clpr": "1750000", "stck_oprc": "1700000",
             "stck_hgpr": "1740000", "stck_lwpr": "1690000", "acml_vol": "100"},
            {"stck_bsop_date": "20261017", "stck_clpr": "1750000", "stck_oprc": "1700000",
             "stck_hgpr": "1760000", "stck_lwpr": "1690000", "acml_vol": "-1"},
            {"stck_bsop_date": " 20261015 ", "stck_clpr": "1,720,000", "stck_oprc": "1,700,000",
             "stck_hgpr": "1,725,000", "stck_lwpr": "1,690,000", "acml_vol": "10"},
            {"stck_bsop_date": "20261015", "stck_clpr": "1730000", "stck_oprc": "1700000",
             "stck_hgpr": "1735000", "stck_lwpr": "1690000", "acml_vol": "10"},
            "not a row",
            {"stck_bsop_date": "2026-10-18", "stck_clpr": "1730000", "stck_oprc": "1700000",
             "stck_hgpr": "1735000", "stck_lwpr": "1690000", "acml_vol": "10"},
            {"stck_bsop_date": 20_261_014, "stck_clpr": 1_719_000, "stck_oprc": 1_700_000,
             "stck_hgpr": 1_725_000, "stck_lwpr": 1_690_000, "acml_vol": 5}
        ]);
        let mut kis = kis_with(&[(key, json!({"rt_cd": "0", "output2": rows}))]);
        let close = fetch_kis_regular_close(&mut kis, "000660", now)
            .await
            .expect("answered")
            .expect("a usable bar");
        assert_eq!(close.close_krw, 1_720_000.0);
        assert_eq!(close.close_date.as_deref(), Some("2026-10-15"));
        for body in [
            json!({"rt_cd": "0", "output2": []}),
            json!({"rt_cd": "0", "output2": {}}),
        ] {
            let mut kis = kis_with(&[(key, body)]);
            let close = fetch_kis_regular_close(&mut kis, "000660", now)
                .await
                .expect("answered");
            assert!(close.is_none());
        }
        let mut refused = ScriptedKis::default();
        assert!(
            fetch_kis_regular_close(&mut refused, "000660", now)
                .await
                .is_err()
        );
    }

    /// `parse_kis_night_futures`: an unknown sign drops the change, not the price; a matching
    /// last trading day alone identifies the contract; another contract, a blank `output1` or a
    /// non-positive first price is no quote; sign `3` is flat whatever the magnitude.
    #[test]
    fn the_night_futures_answer_keeps_its_identity_guard() {
        let now = parse_iso(TUESDAY_NIGHT).expect("an instant");
        let parse = |output1: Value| {
            let payload = with(kis_night(), json!({"output1": output1}));
            parse_kis_night_futures(&payload, "A01612", "202612", now)
                .map_or(Value::Null, |quote| futures_row(&quote))
        };
        let full = night_futures_row("OPEN", TUESDAY_NIGHT);
        assert_json_eq(&parse(kis_night_output1()), &full);
        assert_json_eq(
            &parse(with(kis_night_output1(), json!({"prdy_vrss_sign": "9"}))),
            &with(full.clone(), json!({"change": null, "change_pct": null})),
        );
        assert_json_eq(
            &parse(with(kis_night_output1(), json!({"hts_kor_isnm": ""}))),
            &with(full.clone(), json!({"contract_name": null})),
        );
        assert_json_eq(
            &parse(with(
                kis_night_output1(),
                json!({"hts_kor_isnm": "F 202609", "futs_last_tr_date": "20260910"}),
            )),
            &Value::Null,
        );
        let blank: serde_json::Map<String, Value> = kis_night_output1()
            .as_object()
            .map(|fields| fields.keys().map(|key| (key.clone(), json!(""))).collect())
            .unwrap_or_default();
        assert_json_eq(&parse(Value::Object(blank)), &Value::Null);
        assert_json_eq(
            &parse(with(
                kis_night_output1(),
                json!({"futs_prpr": "0", "stck_prpr": "100"}),
            )),
            &Value::Null,
        );
        assert_json_eq(
            &parse(with(
                kis_night_output1(),
                json!({"prdy_vrss_sign": "3", "futs_prdy_vrss": "", "prdy_vrss": "1.5"}),
            )),
            &with(full, json!({"change": 0.0, "change_pct": 0.0})),
        );
    }

    /// `_us_futures_change_marks` on the futures axis' own shape, on rows without a time (the
    /// section's), without a change, not a row, with a `Z` time (kept as given), on a naive
    /// time (unknown), on the futures blank and on nothing.
    #[test]
    fn the_change_marks_read_the_futures_section_as_python() {
        assert_eq!(
            us_futures_change_marks(Some(&us_futures())),
            (
                vec![0.34, 0.37],
                Some("2026-10-13T12:59:00+00:00".to_owned())
            )
        );
        let mixed = json!({
            "rows": [
                {"symbol": "ES=F", "label": "S&P500 선물", "current": 6712.25,
                 "prev_close": 6689.5, "change_pct": 0.34, "market_time_utc": null},
                {"symbol": "NQ=F", "label": "나스닥100 선물", "current": 24901.75,
                 "prev_close": null, "change_pct": null,
                 "market_time_utc": "2026-10-13T12:57:00+00:00"},
                "not a row",
                {"symbol": "YM=F", "label": "다우 선물", "current": 46000.0,
                 "prev_close": 45945.0, "change_pct": "0.12",
                 "market_time_utc": "2026-10-13T12:58:10Z"}
            ],
            "fetched_at_utc": "2026-10-13T12:59:41+00:00",
            "source": "yahoo",
            "blank_reason": null
        });
        assert_eq!(
            us_futures_change_marks(Some(&mixed)),
            (vec![0.34, 0.12], Some("2026-10-13T12:58:10Z".to_owned()))
        );
        let naive = json!({
            "rows": [
                {"symbol": "ES=F", "change_pct": 0.34, "market_time_utc": "2026-10-13T12:59:00"},
                {"symbol": "NQ=F", "change_pct": -0.21,
                 "market_time_utc": "2026-10-13T12:59:30+00:00"}
            ],
            "fetched_at_utc": "2026-10-13T12:59:41+00:00"
        });
        assert_eq!(
            us_futures_change_marks(Some(&naive)),
            (vec![0.34, -0.21], None)
        );
        let blank = json!({"rows": [], "fetched_at_utc": null, "source": "yahoo",
                           "blank_reason": "선물 시세 조회 실패(Yahoo 무응답) — 실시간 미국 신호 결손."});
        assert_eq!(us_futures_change_marks(Some(&blank)), (Vec::new(), None));
        assert_eq!(us_futures_change_marks(None), (Vec::new(), None));
    }

    /// An overflowed value (a hostile mark × rate) is never a bare `null`: the row is
    /// `NON_FINITE`, names the cells, blanks them, and keeps its finite ones.
    #[test]
    fn an_overflowed_row_is_named_not_a_bare_null() {
        let row = NightQuote {
            symbol: "005930",
            name: "삼성전자",
            venue: Some("binance"),
            price_usd: Some(1e300),
            price_krw: Some(f64::INFINITY),
            close_krw: Some(70_000.0),
            close_date: Some("2026-10-13".to_owned()),
            change_pct: Some(f64::INFINITY),
            cross_venue_diff_pct: None,
            fetched_at_utc: None,
            status: STATUS_OK,
            blank_reason: None,
        };
        let flagged = flag_non_finite(vec![row]).remove(0);
        assert_eq!(flagged.status, STATUS_NON_FINITE);
        assert_eq!(
            (flagged.price_usd, flagged.price_krw, flagged.change_pct),
            (Some(1e300), None, None)
        );
        assert_eq!(flagged.close_krw, Some(70_000.0));
        assert_eq!(
            flagged.blank_reason.as_deref(),
            Some(
                "005930 계산값이 유한하지 않음(price_krw·change_pct) — 원천 응답 값이 비정상이라 비워 둠."
            )
        );
    }

    /// `_kr_night_blank` (the desk projection's own blank is the same value).
    #[test]
    fn the_blank_is_the_python_blank() {
        let reason = "야간 축 조립 실패(RuntimeError).";
        assert_json_eq(
            &kr_night_blank(reason, "EMPTY"),
            &json!({
                "schema": "kr_night_live.v1", "status": "EMPTY", "tokenized": [], "gdr": [],
                "night_futures": {"blank_reason": reason}, "index_perp": null,
                "fear_greed": {"score": null, "label": "판정불가", "available_count": 0,
                               "component_count": 0, "components": [], "blank_reason": reason},
                "usdkrw": null, "usdkrw_blank_reason": reason,
                "source": "binance+hyperliquid+yahoo+kis", "fetched_at_utc": null,
                "as_of": null, "blank_reason": reason
            }),
        );
        assert_eq!(
            kr_night_blank("x", "UNAVAILABLE")["status"],
            json!("UNAVAILABLE")
        );
    }

    /// The calendar rules the Python unit tests pin (`test_night_market.py`), and Binance's
    /// single-row answer with the venue's own time.
    #[test]
    fn contract_session_and_trading_day_rules_match_python() {
        let at = |text: &str| parse_iso(text).expect("an instant");
        for (moment, code) in [
            ("2026-08-02T02:00:00+09:00", "A01609"),
            ("2026-09-10T15:44:00+09:00", "A01609"),
            ("2026-09-10T15:46:00+09:00", "A01612"),
            ("2026-12-10T15:46:00+09:00", "A01703"),
            ("2027-01-05T09:00:00+09:00", "A01703"),
            ("2026-10-13T13:00:00+00:00", "A01612"),
        ] {
            assert_eq!(near_month_contract(at(moment)).0, code, "{moment}");
        }
        assert_eq!(
            near_month_contract(at(TUESDAY_NIGHT)).1,
            "202612".to_owned()
        );
        for (moment, state) in [
            ("2026-08-03T17:59:00+09:00", "CLOSED"),
            ("2026-08-03T18:00:00+09:00", "OPEN"),
            ("2026-08-04T04:59:00+09:00", "OPEN"),
            ("2026-08-04T05:00:00+09:00", "CLOSED"),
            ("2026-08-08T02:00:00+09:00", "OPEN"),
            ("2026-08-08T18:00:00+09:00", "CLOSED"),
            ("2026-08-09T02:00:00+09:00", "CLOSED"),
            ("2026-08-02T02:48:00+09:00", "CLOSED"),
        ] {
            assert_eq!(night_session_state(at(moment)), state, "{moment}");
        }
        for (moment, day) in [
            ("2026-10-13T13:00:00+00:00", "2026-10-13"),
            ("2026-10-13T06:59:59+00:00", "2026-10-12"),
            ("2026-10-17T03:00:00+00:00", "2026-10-16"),
            ("2026-10-19T00:30:00+00:00", "2026-10-16"),
        ] {
            assert_eq!(expected_last_kr_trade_date(at(moment)), day, "{moment}");
        }
        let marks = parse_binance_premium_index(
            &json!({"symbol": "SAMSUNGUSDT", "markPrice": "162.97020014", "time": 1_785_605_946_143_i64}),
        );
        let mark = marks.get("SAMSUNGUSDT").expect("the row");
        assert_eq!(
            (mark.venue, mark.price_usd, mark.fetched_at_utc.as_deref()),
            (
                "binance",
                162.97020014,
                Some("2026-08-01T17:39:06.143000+00:00")
            )
        );
    }
}
