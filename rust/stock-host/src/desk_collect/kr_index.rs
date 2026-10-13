//! The KR index axis (`live_axes._kr_index_live` over
//! `stockbot/markets/kr/sources/kis_index_realtime.py` `KisIndexRealtimeProvider`): the KOSPI
//! composite and KOSPI200, the KOSDAQ composite and the KOSPI industry indices read live through
//! the KIS domestic index TRs — the desk's `kr_index_live` section
//! (`{"index": …, "kosdaq": …, "sectors": …}`, one quote block each).
//!
//! # One run
//!
//! Three calls, always in this order, each fail-soft on its own (a failed call blanks only its
//! block):
//! 1. `index` — `FHMIF10000000` (futures/options `inquire-price`, `F` / `101W09`): the KOSPI
//!    composite is `output2`, KOSPI200 `output3` (`output1`, the future's body, is not read);
//! 2. `kosdaq` — `FHPUP02140000` (industry index `inquire-index-category-price`, ISCD `1001`): the
//!    composite is `output1` **only** (`output2` is the KOSPI industry list whatever ISCD was
//!    asked; Python's 2026-07-22 incident returned the KOSPI level as KOSDAQ). `output1` carries
//!    no name and no code, so the row is named by what Python's `str(None)` makes of them — see
//!    "Python's `None`" below;
//! 3. `sectors` — the same TR with ISCD `0001`: every parsable `output2` row.
//!
//! A row is kept when it is an object with a name (`str(hts_kor_isnm).strip()`, else the
//! composite's default), a price that is finite and `> 0`, finite change fields and a known sign
//! code (`1`/`2` up, `3` flat, `4`/`5` down — the magnitude is `abs`, the sign comes from
//! `prdy_vrss_sign` only). Each block keeps at most 40 rows. A block with rows is observed at the
//! context's clock; a block without says why (`blank_reason`): a failed call
//! (`KIS … 조회 실패(KisApiError).`), an answer without usable rows
//! (`… 응답에 사용 가능한 행 없음(rt_cd=…).`), an answer that is no object
//! (`… 응답 형식 오류.`). Without a quote client the three blocks are the credential-absent blank
//! ([`kr_index_blank`]) and nothing else runs.
//!
//! # The plausibility guard
//!
//! Every row gets a verdict from the completed daily index cache
//! (`<state_dir>/{kospi,kosdaq}_index_history.json`, **read only**): the latest three completed
//! closes are tried as the base of the live change; one reproducing it within 0.5 percentage
//! points is `PASS`, none is `FAIL`, no usable cache (absent, damaged, stale beyond 7 days, no
//! axis — only the KOSPI composite `0001 종합` and the KOSDAQ composite have one) is `UNKNOWN`. A
//! move beyond 12 % is `suspect` unless the cache reproduced it (then a `plausibility_note`);
//! `FAIL` is `suspect`. The row and its raw value are always kept. The file is read as
//! `atomic_json.read_json` read it: a Windows sharing or permission denial is retried six times
//! (10 ms·2ⁿ apart) before it is `TransientAccessError`.
//!
//! # The off-session repair
//!
//! Outside the KRX change window (a trading day, 09:00 ≤ KST < 15:40) KIS answers the pre-open
//! reset: the previous close with every change field 0. The three blocks are then replaced by the
//! first of: the completed daily cache's last two closes (index and KOSDAQ only, whatever the live
//! level was — `basis: COMPLETED_DAILY_BAR`), the stored `prior` block when it is at the same
//! level and holds a real move (`basis: LAST_MEANINGFUL_CAPTURE`), the live block when it is not
//! all zero, the reset blank. `prior` is the stored observation's payload of the previous run (a
//! fresh process has no other memory; Python's `prior_kr_index_reader` hook is not installed by
//! the desk job). A block's `fetched_at_utc` of a daily-cache block is the cache file's mtime.
//!
//! # The window's holiday table
//!
//! Python asks the XKRX holiday table (`xkrx_calendar_or_none()`, built in its own process). The
//! Python job publishes the same table as data on every run — the `kr_calendar` observation of
//! the desk store (`build.py` `build_kr_calendar`, schema `xkrx_holidays.v1`) — and the desk
//! collection passes the stored row ([`KrHolidayTable::from_observation`]) to
//! [`kr_index_live_with_calendar`]. Its verdict is `XkrxHolidayCalendar.is_open_day`'s: an ad-hoc
//! closure is closed, a date inside the table's session bounds is open unless listed closed (a
//! weekday) or open when listed (a weekend day), a date outside them is the weekday rule (Python's
//! `DateOutOfBounds` → unknown → weekday). No row, a row of another schema or a row that is not
//! `OBSERVED` (Python's `None` calendar) is the weekday rule — as [`kr_index_live`] always is.
//! What remains different: the table is the Python job's last published one, not one built at
//! this instant, and before the Python job has published one the weekday rule stands where a
//! Python process would have built the calendar.
//!
//! # Deliberate differences from Python
//!
//! * **A damaged daily cache in the repair.** Python lets the exception out of `_kr_index_live`
//!   (the repair is outside its `try`), so nothing is published. Here the repair goes on to the
//!   next source, the block carries `daily_block_error` (and a reset blank ends with it); the
//!   same names are used for a cache whose last two closes make a non-finite change (a subnormal
//!   previous close would make Python publish `inf`, which its store refuses).
//! * **Common keys of two blocks.** `_same_index_level` returns on the first common row of a
//!   Python `set` (arbitrary order); here the first common row of the older block in row order.
//! * **Python's `None` (kept, not a difference).** `str(row.get("hts_kor_isnm", ""))` of a JSON
//!   `null` is `"None"`, a non-empty name, so the KOSDAQ composite — whose `output1` carries
//!   `null` for name and code — is named `None` with code `None` and the default `코스닥 종합`
//!   never applies; kept as is. (`코스닥 종합` appears only when the key is absent or empty.)
//! * **Exception names.** `client.query` raised `KisApiError` for every failed call (transport,
//!   HTTP, non-JSON, `rt_cd`) and `KisAuthError` for a token failure; a Rust failure is named
//!   `KisAuthError` when it is a token issuance failure, else `KisApiError`.
//!
//! The provider's last-good snapshots, the process caches and the singleton never hit in a
//! one-shot run and are not ported; `parse_category_composite`'s KOSPI fallback is not reachable
//! from this axis (the KOSPI composite is read by `FHMIF10000000`) and is not ported; the
//! `실시간 지수 provider 조립 실패(…)` blank has no Rust counterpart (a client that cannot be built
//! is no client — the credential-absent blank); the `실시간 지수 조회 실패(…)` blank of a provider
//! contract break is unreachable.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde_json::{Map, Value, json};
use stock_data::calendar::session::{KR_CONTINUOUS_OPEN, KR_MANAGE_SESSION_END};
use stock_data::calendar::{
    TradingDayVerdict, is_in_local_window, local_datetime, local_minute, market_tz,
};
use stock_domain::market::MarketId;
use stock_stream::error::StreamError;
use stock_stream::tape::QuoteApi;

use super::yahoo::finite_text;
use super::{DeskContext, PublicJson};
use crate::legacy_import::desk_projection::pyv::{
    finite, float_value, from_timestamp, isoformat_utc, py_eq, signed_pct,
};
use crate::legacy_import::py::{
    py_clip, py_fixed, py_float_repr, py_round, py_str, py_str_opt, py_strip, truthy, truthy_opt,
};

/// The blocks' `source` of a live answer.
const SOURCE: &str = "kis";
/// The source of a block rebuilt from the completed daily cache.
const DAILY_SOURCE: &str = "kis_daily_close";
/// `_kr_index_live`'s blank without a quote client.
const KIS_ABSENT_REASON: &str =
    "KIS quote 자격증명 부재 — 실시간 지수 조회 불가(KRX 지수 일봉은 완료봉)";
/// The text `reset_reason` carries on every repaired or reset block.
const RESET_REASON: &str = "KIS 장마감 후 전일대비 0 초기화 응답을 제외했습니다.";
/// A reset index or KOSDAQ block with no completed daily bars.
const NO_DAILY_REASON: &str = "장마감 후 0 초기화 감지 · 동일 완료 일봉 미확보";
/// A reset sector block with no last capture.
const NO_SECTOR_CAPTURE_REASON: &str =
    "장마감 후 0 초기화 감지 · 같은 종가의 마지막 업종 포착값 미확보";
/// The note of a block rebuilt from the daily cache.
const DAILY_NOTE: &str = "장마감 후 KIS 완료 일봉 2개로 전일대비를 재계산했습니다.";
/// A cross-check without a daily cache axis (`_NO_REFERENCE_AXIS_REASON`).
const NO_AXIS_REASON: &str = "이 지수의 일봉 캐시 축 없음(캐시는 코스피·코스닥 종합만 보관)";
/// The composite row's name (`_COMPOSITE_NAME`).
const COMPOSITE_NAME: &str = "종합";
/// The KOSDAQ composite's default name (`_KOSDAQ_COMPOSITE_NAME`).
const KOSDAQ_COMPOSITE_NAME: &str = "코스닥 종합";
/// The KOSPI composite's code (`_KOSPI_COMPOSITE_CODE`).
const KOSPI_COMPOSITE_CODE: &str = "0001";
/// Rows a block keeps (`_KR_INDEX_SECTOR_ROWS`).
const MAX_ROWS: usize = 40;
/// `MAX_DAILY_MOVE_PCT`.
const MAX_DAILY_MOVE_PCT: f64 = 12.0;
/// `CHANGE_PCT_TOLERANCE_PCT_POINT`.
const CHANGE_PCT_TOLERANCE_PCT_POINT: f64 = 0.5;
/// `DAILY_CLOSE_BASE_CANDIDATES`.
const DAILY_CLOSE_BASE_CANDIDATES: usize = 3;
/// `DAILY_CACHE_MAX_AGE_DAYS`.
const DAILY_CACHE_MAX_AGE_DAYS: i64 = 7;
/// `atomic_json._ACCESS_RETRY_ATTEMPTS`: reads of a file a Windows contention denies.
const ACCESS_RETRY_ATTEMPTS: u32 = 6;
/// `atomic_json._ACCESS_RETRY_BASE_SEC` (10 ms), doubled after every denied read.
const ACCESS_RETRY_BASE: Duration = Duration::from_millis(10);
/// The `kr_calendar` observation the Python job publishes (`build.py` `KR_CALENDAR_SCHEMA`).
const KR_CALENDAR_SCHEMA: &str = "xkrx_holidays.v1";

/// One TR call of the axis and how its answer is read.
struct Call {
    tr: &'static str,
    path: &'static str,
    params: &'static [(&'static str, &'static str)],
    /// What the failure and no-row sentences call the answer.
    label: &'static str,
    parse: fn(&Value) -> Vec<Quote>,
}

/// `fetch_realtime_index`.
static REALTIME_CALL: Call = Call {
    tr: "FHMIF10000000",
    path: "/uapi/domestic-futureoption/v1/quotations/inquire-price",
    params: &[
        ("FID_COND_MRKT_DIV_CODE", "F"),
        ("FID_INPUT_ISCD", "101W09"),
    ],
    label: "실시간 지수",
    parse: parse_realtime_index,
};

/// `fetch_kosdaq_index` (`SECTOR_KOSDAQ_PARAMS`).
static KOSDAQ_CALL: Call = Call {
    tr: "FHPUP02140000",
    path: "/uapi/domestic-stock/v1/quotations/inquire-index-category-price",
    params: &[
        ("FID_COND_MRKT_DIV_CODE", "U"),
        ("FID_INPUT_ISCD", "1001"),
        ("FID_COND_SCR_DIV_CODE", "20214"),
        ("FID_MRKT_CLS_CODE", "K"),
        ("FID_BLNG_CLS_CODE", "0"),
    ],
    label: "종합지수",
    parse: parse_kosdaq_composite,
};

/// `fetch_sector_quotes` (`SECTOR_KOSPI_PARAMS`).
static SECTOR_CALL: Call = Call {
    tr: "FHPUP02140000",
    path: "/uapi/domestic-stock/v1/quotations/inquire-index-category-price",
    params: &[
        ("FID_COND_MRKT_DIV_CODE", "U"),
        ("FID_INPUT_ISCD", "0001"),
        ("FID_COND_SCR_DIV_CODE", "20214"),
        ("FID_MRKT_CLS_CODE", "K"),
        ("FID_BLNG_CLS_CODE", "0"),
    ],
    label: "업종 시세",
    parse: parse_sector_quotes,
};

/// `IndexQuote` before its verdict: the sign-normalised change fields.
#[derive(Clone, Debug)]
struct Quote {
    code: String,
    name: String,
    current: f64,
    change: f64,
    change_pct: f64,
}

/// `str(row.get(key, ""))` of an object row (an absent key is the empty text, a JSON `null` is
/// Python's `"None"`).
fn str_key(row: &Map<String, Value>, key: &str) -> String {
    row.get(key).map_or_else(String::new, py_str)
}

/// `_signed`: the magnitude signed by `prdy_vrss_sign`; an unknown code drops the row.
fn signed(magnitude: f64, sign_code: &str) -> Option<f64> {
    let magnitude = magnitude.abs();
    match sign_code {
        "1" | "2" => Some(magnitude),
        "4" | "5" => Some(-magnitude),
        "3" => Some(0.0),
        _ => None,
    }
}

/// `parse_index_quote`: one answer row to a quote (module doc), `None` when it is dropped.
fn parse_index_quote(row: Option<&Value>, default_name: Option<&str>) -> Option<Quote> {
    let Some(Value::Object(row)) = row else {
        return None;
    };
    let shown = str_key(row, "hts_kor_isnm");
    let name = match py_strip(&shown) {
        "" => default_name.unwrap_or("").to_owned(),
        text => text.to_owned(),
    };
    if name.is_empty() {
        return None;
    }
    let current = finite_text(row.get("bstp_nmix_prpr")).filter(|price| *price > 0.0)?;
    let raw_change = finite_text(row.get("bstp_nmix_prdy_vrss"))?;
    let raw_pct = finite_text(row.get("bstp_nmix_prdy_ctrt"))?;
    let sign = str_key(row, "prdy_vrss_sign");
    let sign = py_strip(&sign);
    let change = signed(raw_change, sign)?;
    let change_pct = signed(raw_pct, sign)?;
    Some(Quote {
        code: py_strip(&str_key(row, "bstp_cls_code")).to_owned(),
        name,
        current,
        change,
        change_pct,
    })
}

/// `parse_realtime_index`: `output2` (KOSPI composite) then `output3` (KOSPI200).
fn parse_realtime_index(payload: &Value) -> Vec<Quote> {
    let Value::Object(payload) = payload else {
        return Vec::new();
    };
    ["output2", "output3"]
        .into_iter()
        .filter_map(|key| parse_index_quote(payload.get(key), None))
        .collect()
}

/// `parse_sector_quotes`: every parsable `output2` row.
fn parse_sector_quotes(payload: &Value) -> Vec<Quote> {
    let Some(Value::Array(rows)) = payload.get("output2") else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| parse_index_quote(Some(row), None))
        .collect()
}

/// `parse_category_composite(…, default_name="코스닥 종합", allow_sector_fallback=False)`.
fn parse_kosdaq_composite(payload: &Value) -> Vec<Quote> {
    if !payload.is_object() {
        return Vec::new();
    }
    parse_index_quote(payload.get("output1"), Some(KOSDAQ_COMPOSITE_NAME))
        .into_iter()
        .collect()
}

/// The exception class Python's `client.query` raised for a failed call (module doc).
fn kis_error_name(err: &StreamError) -> &'static str {
    match err {
        StreamError::Rest { reason } if reason.starts_with("token issuance") => "KisAuthError",
        _ => "KisApiError",
    }
}

/// One call (`fetch_realtime_index` / `fetch_kosdaq_index` / `fetch_sector_quotes`): the quotes
/// and the sentence that stands when there are none.
async fn fetch_quotes<A: QuoteApi>(kis: &mut A, call: &Call) -> (Vec<Quote>, String) {
    match kis.get(call.path, call.tr, call.params).await {
        Err(err) => (
            Vec::new(),
            format!("KIS {} 조회 실패({}).", call.label, kis_error_name(&err)),
        ),
        Ok(payload) => {
            let reason = if payload.is_object() {
                format!(
                    "KIS {} 응답에 사용 가능한 행 없음(rt_cd={}).",
                    call.label,
                    py_clip(&py_str_opt(payload.get("rt_cd")), 8)
                )
            } else {
                format!("KIS {} 응답 형식 오류.", call.label)
            };
            ((call.parse)(&payload), reason)
        }
    }
}

// ── the completed daily index cache ────────────────────────────────────────────────────────

/// `{date: [open, high, low, close] | None}` (`krx_index_history.load_cache`).
type DailyCache = BTreeMap<String, Option<[f64; 4]>>;

/// Why the cache could not be read: what Python's `load_cache` raised.
#[derive(Clone, Copy, Debug)]
enum CacheFault {
    /// An `OSError` or `ValueError` (the guard says `판독 실패`).
    Unreadable(&'static str),
    /// Any other exception (the guard says `기준 조회 실패`).
    Unexpected(&'static str),
}

/// `index_history_cache_path`.
fn cache_path(market: &str, state_dir: &Path) -> PathBuf {
    state_dir.join(format!("{}_index_history.json", market.to_lowercase()))
}

/// `ohlcv_issue_values(o, h, l, c, 0.0) is None`: finite, positive, open and close inside
/// `[low, high]` within a relative tolerance.
fn ohlc_ok([open, high, low, close]: [f64; 4]) -> bool {
    if ![open, high, low, close]
        .iter()
        .all(|price| price.is_finite() && *price > 0.0)
    {
        return false;
    }
    let tolerance = 1e-9 * high.abs().max(low.abs()).max(1.0);
    !(high < open.max(close) - tolerance
        || low > open.min(close) + tolerance
        || high < low - tolerance)
}

/// `atomic_json._is_transient_access`: on Windows a permission denial or a sharing or lock
/// violation (`winerror` 5, 32, 33) is contention, never on another platform.
fn transient_access(err: &std::io::Error) -> bool {
    cfg!(windows)
        && (err.kind() == std::io::ErrorKind::PermissionDenied
            || matches!(err.raw_os_error(), Some(5 | 32 | 33)))
}

/// `atomic_json.read_json`'s read (`retry_transient_access`): a contention is read again after
/// 10 ms·2ⁿ, six reads in all; any other failure, or the sixth denial, is returned.
fn read_with_retry(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut attempt = 0;
    loop {
        match std::fs::read(path) {
            Err(err) if transient_access(&err) && attempt + 1 < ACCESS_RETRY_ATTEMPTS => {
                std::thread::sleep(ACCESS_RETRY_BASE * 2_u32.pow(attempt));
                attempt += 1;
            }
            read => return read,
        }
    }
}

/// The exception class Python's read raised for `err` (an absent file is no error there).
fn os_error_name(err: &std::io::Error) -> &'static str {
    if transient_access(err) {
        "TransientAccessError"
    } else {
        match err.kind() {
            std::io::ErrorKind::PermissionDenied => "PermissionError",
            std::io::ErrorKind::IsADirectory => "IsADirectoryError",
            std::io::ErrorKind::NotADirectory => "NotADirectoryError",
            _ => "OSError",
        }
    }
}

/// `krx_index_history.load_cache`: an absent file, a foreign version or a damaged shape is an
/// empty cache; a file that cannot be read or parsed is a [`CacheFault`].
fn load_cache(path: &Path) -> Result<DailyCache, CacheFault> {
    let bytes = match read_with_retry(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(DailyCache::new()),
        Err(err) => return Err(CacheFault::Unreadable(os_error_name(&err))),
    };
    let text =
        String::from_utf8(bytes).map_err(|_| CacheFault::Unreadable("UnicodeDecodeError"))?;
    let doc: Value =
        serde_json::from_str(&text).map_err(|_| CacheFault::Unreadable("JSONDecodeError"))?;
    let Value::Object(doc) = &doc else {
        // `data.get(...)` on a truthy non-mapping raises; a falsy one is "no data".
        return if truthy(&doc) {
            Err(CacheFault::Unexpected("AttributeError"))
        } else {
            Ok(DailyCache::new())
        };
    };
    let version_is_one = doc.get("version").is_some_and(|v| py_eq(v, &json!(1)));
    let Some(Value::Object(bars)) = doc.get("bars") else {
        return Ok(DailyCache::new());
    };
    if doc.is_empty() || !version_is_one {
        return Ok(DailyCache::new());
    }
    let mut cache = DailyCache::new();
    for (day, value) in bars {
        match value {
            Value::Null => {
                cache.insert(day.clone(), None);
            }
            Value::Array(items) if items.len() == 4 => {
                let numbers: Option<Vec<f64>> = items
                    .iter()
                    .map(|item| match item {
                        Value::Number(number) => number.as_f64(),
                        Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
                        _ => None,
                    })
                    .collect();
                if let Some(numbers) = numbers
                    && let [open, high, low, close] = numbers[..]
                    && ohlc_ok([open, high, low, close])
                {
                    cache.insert(day.clone(), Some([open, high, low, close]));
                }
            }
            _ => {}
        }
    }
    Ok(cache)
}

/// `cache_to_bars`: `(date, [o, h, l, c])` of the trading days, oldest first.
fn cache_to_bars(cache: &DailyCache) -> Vec<(&str, [f64; 4])> {
    cache
        .iter()
        .filter_map(|(day, bar)| bar.map(|bar| (day.as_str(), bar)))
        .filter(|(_, bar)| ohlc_ok(*bar))
        .collect()
}

/// `YYYYMMDD` as a date (a cache key Python's `date(...)` / `strptime` would refuse is none).
fn trading_date(text: &str) -> Option<NaiveDate> {
    if text.len() != 8 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let year: i32 = text.get(0..4)?.parse().ok()?;
    let month: u32 = text.get(4..6)?.parse().ok()?;
    let day: u32 = text.get(6..8)?.parse().ok()?;
    if year < 1 {
        return None;
    }
    NaiveDate::from_ymd_opt(year, month, day)
}

/// `DailyCloseRef`: the recent completed closes (newest first) or why there are none.
struct DailyCloseRef {
    closes: Vec<f64>,
    latest_date: Option<String>,
    unknown_reason: Option<String>,
}

impl DailyCloseRef {
    /// A reference with no closes, saying why.
    fn none(latest_date: Option<String>, reason: String) -> DailyCloseRef {
        DailyCloseRef {
            closes: Vec::new(),
            latest_date,
            unknown_reason: Some(reason),
        }
    }
}

/// `daily_close_reference`: the daily cache's recent closes; absent, damaged or stale is a
/// reference with a reason, never a pass.
fn daily_close_reference(market: &str, state_dir: &Path, today: NaiveDate) -> DailyCloseRef {
    let cache = match load_cache(&cache_path(market, state_dir)) {
        Ok(cache) => cache,
        Err(CacheFault::Unreadable(name)) => {
            return DailyCloseRef::none(
                None,
                format!("{market} 일봉 캐시 판독 실패({name}) — 교차검증 보류"),
            );
        }
        Err(CacheFault::Unexpected(name)) => {
            return DailyCloseRef::none(
                None,
                format!("{market} 교차검증 기준 조회 실패({name}) — 판정 보류"),
            );
        }
    };
    let bars = cache_to_bars(&cache);
    let Some((latest, _)) = bars.last() else {
        return DailyCloseRef::none(
            None,
            format!("{market} 일봉 캐시에 유효 완료봉 없음(warmup 미실행) — 교차검증 보류"),
        );
    };
    let latest = (*latest).to_owned();
    let Some(age) = trading_date(&latest).map(|day| (today - day).num_days()) else {
        return DailyCloseRef::none(
            None,
            format!("{market} 일봉 캐시 최신 거래일({latest}) 해석 불가 — 교차검증 보류"),
        );
    };
    if age > DAILY_CACHE_MAX_AGE_DAYS {
        return DailyCloseRef::none(
            Some(latest.clone()),
            format!(
                "{market} 일봉 캐시가 {age}일 낡음(최신 {latest}) — 기준 종가 신뢰 불가로 교차검증 보류"
            ),
        );
    }
    DailyCloseRef {
        closes: bars
            .iter()
            .rev()
            .take(DAILY_CLOSE_BASE_CANDIDATES)
            .map(|(_, bar)| bar[3])
            .collect(),
        latest_date: Some(latest),
        unknown_reason: None,
    }
}

// ── the plausibility guard ─────────────────────────────────────────────────────────────────

/// `ChangeVerdict`.
struct Verdict {
    suspect: bool,
    reason: Option<String>,
    cross: &'static str,
    note: Option<String>,
}

/// `check_change_plausibility` (module doc, "The plausibility guard").
fn check_change_plausibility(quote: &Quote, reference: &DailyCloseRef) -> Verdict {
    let pct = quote.change_pct;
    let max_move = py_fixed(MAX_DAILY_MOVE_PCT, 1);
    let mut cross = "UNKNOWN";
    let mut note = reference
        .unknown_reason
        .clone()
        .filter(|reason| !reason.is_empty())
        .unwrap_or_else(|| "기준 일봉 없음".to_owned());
    if !reference.closes.is_empty() {
        let mut tried: Vec<String> = Vec::new();
        let mut matched: Option<f64> = None;
        for &base in &reference.closes {
            if !base.is_finite() || base <= 0.0 {
                continue;
            }
            let self_pct = (quote.current - base) / base * 100.0;
            tried.push(format!("{}→{}", py_fixed(base, 2), signed_pct(self_pct)));
            if (self_pct - pct).abs() <= CHANGE_PCT_TOLERANCE_PCT_POINT {
                matched = Some(base);
                break;
            }
        }
        if let Some(base) = matched {
            cross = "PASS";
            note = format!(
                "기준종가 {} · 캐시 최신 {}",
                py_fixed(base, 2),
                reference.latest_date.as_deref().unwrap_or("None")
            );
        } else if !tried.is_empty() {
            cross = "FAIL";
            note = format!(
                "일봉 캐시 최근 종가 {} 어느 것으로도 재현 불가",
                tried.join("·")
            );
        }
    }
    let out_of_range = pct.abs() > MAX_DAILY_MOVE_PCT;
    let mut reasons: Vec<String> = Vec::new();
    if cross == "FAIL" {
        reasons.push(format!("일봉 캐시 교차검증 실패({note})"));
        if out_of_range {
            reasons.push(format!("역대 최대 일간 변동(±{max_move}%) 초과"));
        }
    } else if out_of_range && cross == "PASS" {
        return Verdict {
            suspect: false,
            reason: None,
            cross,
            note: Some(format!(
                "원값 {} 는 역대 최대 일간 변동(±{max_move}%)을 넘지만 KIS 일봉 캐시가 같은 값을 재현({note}) — 같은 KIS 원천이라 독립 검증은 아님",
                signed_pct(pct)
            )),
        };
    } else if out_of_range {
        reasons.push(format!(
            "역대 최대 일간 변동(±{max_move}%) 초과 · 교차검증 {cross}({note})"
        ));
    }
    if reasons.is_empty() {
        return Verdict {
            suspect: false,
            reason: None,
            cross,
            note: None,
        };
    }
    Verdict {
        suspect: true,
        reason: Some(format!(
            "등락률 타당성 실패 — 원값 {}(지수 {}): {}. 원값 보존",
            signed_pct(pct),
            py_fixed(quote.current, 2),
            reasons.join(" · ")
        )),
        cross,
        note: None,
    }
}

/// `_kospi_composite_market`: only the KOSPI composite row has a daily cache axis.
fn kospi_composite_market(quote: &Quote) -> Option<&'static str> {
    (quote.code == KOSPI_COMPOSITE_CODE && quote.name == COMPOSITE_NAME).then_some("KOSPI")
}

/// `_kosdaq_market`: the one row of the KOSDAQ call is the KOSDAQ axis.
fn kosdaq_market(_quote: &Quote) -> Option<&'static str> {
    Some("KOSDAQ")
}

/// `apply_plausibility` + `_kr_index_quotes`' rows: every quote with its verdict (the cache is
/// read once a market), the first [`MAX_ROWS`] kept.
fn guarded_rows(
    quotes: &[Quote],
    market_of: fn(&Quote) -> Option<&'static str>,
    state_dir: &Path,
    today: NaiveDate,
) -> Vec<Value> {
    let no_axis = DailyCloseRef::none(None, NO_AXIS_REASON.to_owned());
    let mut memo: BTreeMap<&'static str, DailyCloseRef> = BTreeMap::new();
    let mut rows = Vec::new();
    for quote in quotes.iter().take(MAX_ROWS) {
        let verdict = match market_of(quote) {
            None => check_change_plausibility(quote, &no_axis),
            Some(market) => {
                let reference = memo
                    .entry(market)
                    .or_insert_with(|| daily_close_reference(market, state_dir, today));
                check_change_plausibility(quote, reference)
            }
        };
        rows.push(json!({
            "code": quote.code,
            "name": quote.name,
            "current": float_value(Some(quote.current)),
            "change": float_value(Some(quote.change)),
            "change_pct": float_value(Some(quote.change_pct)),
            "suspect": verdict.suspect,
            "suspect_reason": verdict.reason,
            "plausibility_note": verdict.note,
            "cross_check": verdict.cross,
        }));
    }
    rows
}

// ── blocks ─────────────────────────────────────────────────────────────────────────────────

/// One quote block (`_kr_index_quotes`).
fn quote_block(
    rows: Vec<Value>,
    fetched_at: Option<String>,
    blank_reason: Option<String>,
) -> Value {
    json!({
        "rows": rows,
        "fetched_at_utc": fetched_at,
        "source": SOURCE,
        "blank_reason": blank_reason,
    })
}

/// `live_axes._kr_index_blank(reason)`: the three blocks without quotes, saying why.
pub fn kr_index_blank(reason: &str) -> Value {
    let blank = quote_block(Vec::new(), None, Some(reason.to_owned()));
    json!({"index": blank.clone(), "kosdaq": blank.clone(), "sectors": blank})
}

/// One call's block: the guarded rows observed at `stamp`, or the blank with `empty_reason`.
async fn read_block<H: PublicJson, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    call: &Call,
    market_of: fn(&Quote) -> Option<&'static str>,
) -> Option<Value> {
    let kis = ctx.kis.as_mut()?;
    let (quotes, empty_reason) = fetch_quotes(kis, call).await;
    if quotes.is_empty() {
        return Some(quote_block(Vec::new(), None, Some(empty_reason)));
    }
    let stamp = ctx.now_iso();
    let today = ctx.now().date_naive();
    let rows = guarded_rows(&quotes, market_of, &ctx.state_dir, today);
    Some(quote_block(rows, Some(stamp), None))
}

// ── the off-session repair ─────────────────────────────────────────────────────────────────

/// `math.isclose(a, b, rel_tol=1e-7, abs_tol=0.02)`.
fn isclose(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= (1e-7 * a.abs().max(b.abs())).max(0.02)
}

/// `_all_change_fields_zero`: a populated block whose every row has reset both changes to zero.
fn all_change_fields_zero(block: &Value) -> bool {
    let Some(Value::Array(rows)) = block.get("rows") else {
        return false;
    };
    !rows.is_empty()
        && rows.iter().all(|row| {
            row.as_object().is_some_and(|row| {
                finite(row.get("change")).is_some_and(|change| change == 0.0)
                    && finite(row.get("change_pct")).is_some_and(|pct| pct == 0.0)
            })
        })
}

/// `{str(code or name or ""): _finite(current)}` of a block's rows, in first-seen key order.
fn levels(block: &Value) -> Option<Vec<(String, Option<f64>)>> {
    let Some(Value::Array(rows)) = block.get("rows") else {
        return None;
    };
    let mut out: Vec<(String, Option<f64>)> = Vec::new();
    for row in rows {
        let Value::Object(row) = row else {
            continue;
        };
        let pick = if truthy_opt(row.get("code")) {
            row.get("code")
        } else if truthy_opt(row.get("name")) {
            row.get("name")
        } else {
            None
        };
        let key = pick.map_or_else(String::new, py_str);
        let level = finite(row.get("current"));
        match out.iter_mut().find(|(known, _)| *known == key) {
            Some(slot) => slot.1 = level,
            None => out.push((key, level)),
        }
    }
    Some(out)
}

/// `_same_index_level`: the first row both blocks hold at a usable level decides.
fn same_index_level(left: &Value, right: &Value) -> bool {
    let (Some(left), Some(right)) = (levels(left), levels(right)) else {
        return false;
    };
    for (key, a) in &left {
        let Some((_, b)) = right.iter().find(|(known, _)| known == key) else {
            continue;
        };
        if let (Some(a), Some(b)) = (a, b) {
            return isclose(*a, *b);
        }
    }
    false
}

/// `_meaningful_prior_block`: the stored block, at the same level and holding a real move,
/// marked `LAST_MEANINGFUL_CAPTURE`.
fn meaningful_prior_block(prior: Option<&Value>, fresh: &Value) -> Option<Value> {
    let prior = prior?;
    let Value::Object(map) = prior else {
        return None;
    };
    if !same_index_level(prior, fresh) {
        return None;
    }
    let Some(Value::Array(rows)) = map.get("rows") else {
        return None;
    };
    let moved = |value: Option<&Value>| finite(value).unwrap_or(0.0).abs() > 1e-12;
    if !rows.iter().any(|row| {
        row.as_object()
            .is_some_and(|row| moved(row.get("change")) || moved(row.get("change_pct")))
    }) {
        return None;
    }
    let mut block = map.clone();
    block.insert("basis".to_owned(), json!("LAST_MEANINGFUL_CAPTURE"));
    block.insert("reset_reason".to_owned(), json!(RESET_REASON));
    Some(Value::Object(block))
}

/// The cache file's mtime as `datetime.fromtimestamp(st_mtime, UTC).isoformat()`.
fn modified_iso(path: &Path) -> Value {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|elapsed| from_timestamp(elapsed.as_secs_f64()))
        .and_then(isoformat_utc)
        .map_or(Value::Null, Value::String)
}

/// `_completed_daily_index_block(market, require_matching_quote=False)`: one composite row from the
/// cache's last two completed closes. `Err` names a cache the move cannot be built from (module
/// doc, "A damaged daily cache").
fn completed_daily_index_block(market: &str, state_dir: &Path) -> Result<Option<Value>, String> {
    let path = cache_path(market, state_dir);
    let cache = load_cache(&path).map_err(|fault| match fault {
        CacheFault::Unreadable(name) => format!("{market} 일봉 캐시 판독 실패({name})"),
        CacheFault::Unexpected(name) => format!("{market} 일봉 캐시 해석 실패({name})"),
    })?;
    let bars = cache_to_bars(&cache);
    let [.., (_, previous), (latest_day, latest)] = bars[..] else {
        return Ok(None);
    };
    let (previous, latest) = (previous[3], latest[3]);
    if previous <= 0.0 {
        return Ok(None);
    }
    let change = latest - previous;
    let change_pct = change / previous * 100.0;
    if !change.is_finite() || !change_pct.is_finite() {
        return Err(format!(
            "{market} 완료 일봉 등락률 비유한(전일 종가 {} 가 0 에 가까움)",
            py_float_repr(previous)
        ));
    }
    let Some(data_date) = trading_date(latest_day) else {
        return Err(format!("{market} 일봉 캐시 거래일 해석 실패(ValueError)"));
    };
    let (code, name) = if market == "KOSPI" {
        (KOSPI_COMPOSITE_CODE, COMPOSITE_NAME)
    } else {
        ("", KOSDAQ_COMPOSITE_NAME)
    };
    Ok(Some(json!({
        "rows": [{
            "code": code,
            "name": name,
            "current": float_value(Some(py_round(latest, 2))),
            "change": float_value(Some(py_round(change, 2))),
            "change_pct": float_value(Some(py_round(change_pct, 2))),
            "suspect": false,
            "suspect_reason": null,
            "plausibility_note": DAILY_NOTE,
        }],
        "fetched_at_utc": modified_iso(&path),
        "source": DAILY_SOURCE,
        "data_date": data_date.format("%Y-%m-%d").to_string(),
        "basis": "COMPLETED_DAILY_BAR",
        "reset_reason": RESET_REASON,
        "blank_reason": null,
    })))
}

/// The block of a reset with nothing to put in its place.
fn reset_blank(source: &str, reason: &str, fault: Option<&str>) -> Value {
    let reason = match fault {
        Some(fault) => format!("{reason} · {fault}"),
        None => reason.to_owned(),
    };
    json!({
        "rows": [],
        "fetched_at_utc": null,
        "source": source,
        "blank_reason": reason,
        "reset_reason": RESET_REASON,
    })
}

/// `prior.get(key)` of a prior that is a mapping (`prior if isinstance(prior, dict) else {}`).
fn stored<'a>(prior: Option<&'a Map<String, Value>>, key: &str) -> Option<&'a Value> {
    prior.and_then(|prior| prior.get(key))
}

/// `_repair_off_session_zero_reset` below its window test: the three blocks replaced as the
/// module doc says.
fn repair([index, kosdaq, sectors]: [Value; 3], prior: Option<&Value>, state_dir: &Path) -> Value {
    let prior = prior.and_then(Value::as_object);
    let mut section = Map::new();
    for (key, market, observed) in [("index", "KOSPI", index), ("kosdaq", "KOSDAQ", kosdaq)] {
        let (daily, fault) = match completed_daily_index_block(market, state_dir) {
            Ok(block) => (block, None),
            Err(why) => (None, Some(why)),
        };
        let mut block = daily
            .or_else(|| meaningful_prior_block(stored(prior, key), &observed))
            .or_else(|| (!all_change_fields_zero(&observed)).then(|| observed.clone()))
            .unwrap_or_else(|| reset_blank(DAILY_SOURCE, NO_DAILY_REASON, fault.as_deref()));
        if let (Some(fault), Some(map)) = (fault, block.as_object_mut()) {
            map.insert("daily_block_error".to_owned(), json!(fault));
        }
        section.insert(key.to_owned(), block);
    }
    let block = meaningful_prior_block(stored(prior, "sectors"), &sectors)
        .or_else(|| (!all_change_fields_zero(&sectors)).then_some(sectors))
        .unwrap_or_else(|| reset_blank(SOURCE, NO_SECTOR_CAPTURE_REASON, None));
    section.insert("sectors".to_owned(), block);
    Value::Object(section)
}

// ── the window ─────────────────────────────────────────────────────────────────────────────

/// An ISO date (`date.isoformat()`) of the published holiday table.
fn iso_date(value: &Value) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value.as_str()?, "%Y-%m-%d").ok()
}

/// The XKRX holiday table the Python job publishes as its `kr_calendar` observation (module
/// doc, "The window's holiday table").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KrHolidayTable {
    first_session: NaiveDate,
    last_session: NaiveDate,
    closed_weekdays: BTreeSet<NaiveDate>,
    open_weekend_days: BTreeSet<NaiveDate>,
    ad_hoc_closures: BTreeSet<NaiveDate>,
}

impl KrHolidayTable {
    /// The table of a stored `kr_calendar` payload; `None` unless it is an `xkrx_holidays.v1` row
    /// whose `status` is `OBSERVED` and whose session bounds are dates (an `UNAVAILABLE` row is
    /// Python's `None` calendar: the weekday rule). A listed day that is no date is left out.
    pub fn from_observation(row: &Value) -> Option<KrHolidayTable> {
        let row = row.as_object()?;
        if row.get("schema").and_then(Value::as_str) != Some(KR_CALENDAR_SCHEMA)
            || row.get("status").and_then(Value::as_str) != Some("OBSERVED")
        {
            return None;
        }
        let listed = |key: &str| -> BTreeSet<NaiveDate> {
            row.get(key)
                .and_then(Value::as_array)
                .map(|days| days.iter().filter_map(iso_date).collect())
                .unwrap_or_default()
        };
        Some(KrHolidayTable {
            first_session: row.get("first_session").and_then(iso_date)?,
            last_session: row.get("last_session").and_then(iso_date)?,
            closed_weekdays: listed("closed_weekdays"),
            open_weekend_days: listed("open_weekend_days"),
            ad_hoc_closures: listed("ad_hoc_closures"),
        })
    }
}

impl TradingDayVerdict for KrHolidayTable {
    /// `XkrxHolidayCalendar.is_open_day`: an ad-hoc closure is closed whatever the bounds; inside
    /// the session bounds a weekday is open unless listed closed and a weekend day closed unless
    /// listed open; outside them unknown (the calendar's `DateOutOfBounds`).
    fn is_open_day(&self, date: NaiveDate) -> Option<bool> {
        if self.ad_hoc_closures.contains(&date) {
            return Some(false);
        }
        if date < self.first_session || date > self.last_session {
            return None;
        }
        Some(if date.weekday().num_days_from_monday() < 5 {
            !self.closed_weekdays.contains(&date)
        } else {
            self.open_weekend_days.contains(&date)
        })
    }
}

/// The KRX index change window of `_repair_off_session_zero_reset`: a trading day (the table's
/// verdict when it has one, else the weekday rule) and 09:00 ≤ KST < 15:40.
fn krx_index_change_window(
    now: DateTime<Utc>,
    calendar: Option<&(dyn TradingDayVerdict + Sync)>,
) -> bool {
    let at = now.timestamp_nanos_opt().unwrap_or(i64::MAX);
    let zone = market_tz(MarketId::Kr);
    let day = local_datetime(at, zone).date_naive();
    let trading_day = calendar
        .and_then(|calendar| calendar.is_open_day(day))
        .unwrap_or_else(|| day.weekday().num_days_from_monday() < 5);
    trading_day
        && is_in_local_window(
            local_minute(at, zone),
            KR_CONTINUOUS_OPEN,
            KR_MANAGE_SESSION_END,
        )
}

/// `live_axes._kr_index_live` in a fresh process, the KRX window judged by the weekday rule
/// (Python with no XKRX calendar; module doc, "The window's holiday table"). `prior` is the
/// stored observation's payload, if any.
pub async fn kr_index_live<H: PublicJson, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    prior: Option<&Value>,
) -> Value {
    kr_index_live_with_calendar(ctx, prior, None).await
}

/// [`kr_index_live`] with the holiday table the window test asks — the desk passes the stored
/// [`KrHolidayTable`] (`None` = the weekday rule; a date the table does not cover is the weekday
/// rule too).
pub async fn kr_index_live_with_calendar<H: PublicJson, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    prior: Option<&Value>,
    calendar: Option<&(dyn TradingDayVerdict + Sync)>,
) -> Value {
    let Some(index) = read_block(ctx, &REALTIME_CALL, kospi_composite_market).await else {
        return kr_index_blank(KIS_ABSENT_REASON);
    };
    let Some(kosdaq) = read_block(ctx, &KOSDAQ_CALL, kosdaq_market).await else {
        return kr_index_blank(KIS_ABSENT_REASON);
    };
    let Some(sectors) = read_block(ctx, &SECTOR_CALL, kospi_composite_market).await else {
        return kr_index_blank(KIS_ABSENT_REASON);
    };
    if krx_index_change_window(ctx.now(), calendar) {
        return json!({"index": index, "kosdaq": kosdaq, "sectors": sectors});
    }
    repair([index, kosdaq, sectors], prior, &ctx.state_dir)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};

    use serde_json::{Value, json};
    use stock_data::calendar::TradingDaySet;

    use super::super::clock::parse_iso;
    use super::super::testing::{FakeHttp, ScriptedKis, assert_json_eq, context};
    use super::*;

    /// The harness' clocks: Tuesday 10:00:07 KST (the change window) and 19:00:07 KST.
    const IN_SESSION: &str = "2026-10-13T01:00:07.250000+00:00";
    const OFF_SESSION: &str = "2026-10-13T10:00:07.250000+00:00";
    /// The harness sets every cache file's mtime to this instant.
    const MTIME: &str = "2026-10-13T09:30:00+00:00";
    /// Friday 2026-10-09 10:00:07 KST: a weekday KRX holiday (한글날) inside 09:00–15:40.
    const HOLIDAY: &str = "2026-10-09T01:00:07.250000+00:00";

    const IDX_KEY: &str = "FHMIF10000000|F|101W09";
    const KOSDAQ_KEY: &str = "FHPUP02140000|U|1001|20214|K|0";
    const SECTOR_KEY: &str = "FHPUP02140000|U|0001|20214|K|0";

    const RESET_TEXT: &str = "KIS 장마감 후 전일대비 0 초기화 응답을 제외했습니다.";

    /// A scratch root under the system temp directory, removed on drop.
    struct Temp(PathBuf);

    impl Temp {
        fn new(tag: &str) -> Temp {
            let dir = std::env::temp_dir().join(format!(
                "stock-host-desk-krindex-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            std::fs::create_dir_all(dir.join("state")).expect("a scratch root");
            Temp(dir)
        }

        fn state(&self) -> PathBuf {
            self.0.join("state")
        }

        /// `name` in the state directory, its mtime the harness' [`MTIME`].
        fn write(&self, name: &str, content: &str) {
            let path = self.state().join(name);
            std::fs::write(&path, content).expect("a cache file");
            let at = parse_iso(MTIME).expect("a fixed instant");
            let secs = u64::try_from(at.timestamp()).expect("after the epoch");
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .expect("the cache file")
                .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
                .expect("a settable mtime");
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The harness' `cache_file`: `[c - 5, c + 5, c - 10, c]` bars.
    fn cache_text(closes: &[(&str, Option<f64>)]) -> String {
        let bars: Map<String, Value> = closes
            .iter()
            .map(|(day, close)| {
                (
                    (*day).to_owned(),
                    close.map_or(Value::Null, |c| json!([c - 5.0, c + 5.0, c - 10.0, c])),
                )
            })
            .collect();
        json!({"version": 1, "idx_name": "x", "bars": bars}).to_string()
    }

    /// The harness' `row`.
    fn row(code: &str, name: &str, prpr: &str, vrss: &str, ctrt: &str, sign: &str) -> Value {
        json!({"bstp_cls_code": code, "hts_kor_isnm": name, "bstp_nmix_prpr": prpr,
               "prdy_vrss_sign": sign, "bstp_nmix_prdy_vrss": vrss, "bstp_nmix_prdy_ctrt": ctrt})
    }

    /// The harness' `sector_row`.
    fn sector_row(code: &str, name: &str, prpr: &str, vrss: &str, ctrt: &str, sign: &str) -> Value {
        let mut value = row(code, name, prpr, vrss, ctrt, sign);
        if let Some(map) = value.as_object_mut() {
            map.insert("acml_vol".into(), json!("391092"));
            map.insert("acml_tr_pbmn".into(), json!("24810735"));
            map.insert("acml_vol_rlim".into(), json!("100.00"));
            map.insert("acml_tr_pbmn_rlim".into(), json!(""));
        }
        value
    }

    /// The harness' `INDEX_OK` (the 2026-07-22 FHMIF10000000 answer).
    fn index_ok() -> Value {
        json!({
            "rt_cd": "0", "msg1": "정상처리 되었습니다.", "output1": {},
            "output2": row("0001", "종합", "6747.95", "231.68", "3.56", "2"),
            "output3": row("2001", "KOSPI200", "1073.39", "40.87", "3.96", "2"),
        })
    }

    /// The harness' `KOSDAQ_OK` (the real ISCD 1001 dump: `output1` without name or code, a
    /// KOSPI `output2`).
    fn kosdaq_ok() -> Value {
        json!({
            "rt_cd": "0",
            "output1": {"hts_kor_isnm": null, "bstp_cls_code": null, "bstp_nmix_prpr": "753.34",
                        "bstp_nmix_prdy_vrss": "3.70", "bstp_nmix_prdy_ctrt": "0.49",
                        "prdy_vrss_sign": "2"},
            "output2": [sector_row("0001", "종합", "6747.95", "231.68", "3.56", "2")],
        })
    }

    /// The harness' `SECTORS_OK`.
    fn sectors_ok() -> Value {
        json!({
            "rt_cd": "0",
            "output1": {"bstp_nmix_prpr": "6747.95", "ascn_issu_cnt": "485", "down_issu_cnt": "382"},
            "output2": [
                sector_row("0001", "종합", "6747.95", "231.68", "3.56", "2"),
                sector_row("0002", "대형주", "7418.35", "271.13", "3.79", "2"),
                sector_row("0003", "중형주", "3774.53", "32.23", "0.86", "2"),
            ],
        })
    }

    /// The harness' `zeroed`: every change field 0, sign 3.
    fn zeroed(mut value: Value) -> Value {
        fn zero(value: &mut Value) {
            match value {
                Value::Array(items) => items.iter_mut().for_each(zero),
                Value::Object(map) => {
                    if map.contains_key("bstp_nmix_prdy_vrss") {
                        map.insert("bstp_nmix_prdy_vrss".into(), json!("0.00"));
                        map.insert("bstp_nmix_prdy_ctrt".into(), json!("0.00"));
                        map.insert("prdy_vrss_sign".into(), json!("3"));
                    } else {
                        map.values_mut().for_each(zero);
                    }
                }
                _ => {}
            }
        }
        zero(&mut value);
        value
    }

    /// The three recorded answers.
    fn answers(index: Value, kosdaq: Value, sectors: Value) -> Vec<(&'static str, Value)> {
        vec![
            (IDX_KEY, index),
            (KOSDAQ_KEY, kosdaq),
            (SECTOR_KEY, sectors),
        ]
    }

    /// The harness' `RESET`: the pre-open answers.
    fn reset() -> Vec<(&'static str, Value)> {
        answers(
            zeroed(index_ok()),
            zeroed(kosdaq_ok()),
            zeroed(sectors_ok()),
        )
    }

    /// The axis over `answers` at `now` with the cache `files`; the value and the calls made.
    async fn run(
        tag: &str,
        now: &str,
        answers: Vec<(&str, Value)>,
        files: &[(&str, String)],
        prior: Option<&Value>,
    ) -> (Value, Vec<String>) {
        let temp = Temp::new(tag);
        for (name, content) in files {
            temp.write(name, content);
        }
        let kis = ScriptedKis {
            answers: answers
                .into_iter()
                .map(|(key, answer)| (key.to_owned(), answer))
                .collect(),
            ..ScriptedKis::default()
        };
        let mut ctx = context(FakeHttp::default(), Ok(kis), temp.state(), now);
        let value = kr_index_live(&mut ctx, prior).await;
        let made = ctx
            .kis
            .as_ref()
            .and_then(|kis| kis.calls.lock().ok().map(|calls| calls.clone()))
            .unwrap_or_default();
        (value, made)
    }

    /// A row without a verdict flag (`suspect` false, no reason, no note).
    fn quote(code: &str, name: &str, current: f64, change: f64, pct: f64, cross: &str) -> Value {
        json!({"code": code, "name": name, "current": current, "change": change,
               "change_pct": pct, "suspect": false, "suspect_reason": null,
               "plausibility_note": null, "cross_check": cross})
    }

    /// An observed block.
    fn live(rows: Vec<Value>, at: &str) -> Value {
        json!({"rows": rows, "fetched_at_utc": at, "source": "kis", "blank_reason": null})
    }

    /// A block without quotes.
    fn blank(reason: &str) -> Value {
        json!({"rows": [], "fetched_at_utc": null, "source": "kis", "blank_reason": reason})
    }

    /// The harness' `KOSPI_CLOSES` / `KOSDAQ_CLOSES` caches.
    fn session_caches() -> Vec<(&'static str, String)> {
        vec![
            (
                "kospi_index_history.json",
                cache_text(&[
                    ("20261008", Some(6300.10)),
                    ("20261009", Some(6480.00)),
                    ("20261012", Some(6516.27)),
                ]),
            ),
            (
                "kosdaq_index_history.json",
                cache_text(&[
                    ("20261008", Some(740.0)),
                    ("20261009", Some(745.5)),
                    ("20261012", Some(749.64)),
                ]),
            ),
        ]
    }

    /// The harness' `in_session` (module doc: three calls in order, every row reproduced by the
    /// daily cache where an axis exists, the KOSDAQ composite named by Python's `str(None)`).
    fn in_session_expected() -> Value {
        json!({
            "index": live(vec![
                quote("0001", "종합", 6747.95, 231.68, 3.56, "PASS"),
                quote("2001", "KOSPI200", 1073.39, 40.87, 3.96, "UNKNOWN"),
            ], IN_SESSION),
            "kosdaq": live(vec![quote("None", "None", 753.34, 3.7, 0.49, "PASS")], IN_SESSION),
            "sectors": live(vec![
                quote("0001", "종합", 6747.95, 231.68, 3.56, "PASS"),
                quote("0002", "대형주", 7418.35, 271.13, 3.79, "UNKNOWN"),
                quote("0003", "중형주", 3774.53, 32.23, 0.86, "UNKNOWN"),
            ], IN_SESSION),
        })
    }

    /// Harness case `in_session`: an answer inside the change window is the three observed blocks
    /// as projected (floats; change fields signed by `prdy_vrss_sign`), nothing repaired, the
    /// calls in Python's order with Python's parameter order.
    #[tokio::test]
    async fn in_session_answer_as_python_projects_it() {
        let (value, made) = run(
            "insession",
            IN_SESSION,
            answers(index_ok(), kosdaq_ok(), sectors_ok()),
            &session_caches(),
            None,
        )
        .await;
        assert_json_eq(&value, &in_session_expected());
        assert_eq!(made, [IDX_KEY, KOSDAQ_KEY, SECTOR_KEY]);
    }

    /// Harness case `guard`: a move beyond 12 % that the daily cache reproduces is kept with a
    /// note (the KOSPI composite in `index` and in `sectors`), one it does not is `suspect`
    /// (KOSPI200 and an industry row have no cache axis), the KOSDAQ composite named `코스닥 종합`
    /// from an empty name; a down move is negative, an unknown sign code, an unparsable price, a
    /// non-object row and blank names are dropped.
    #[tokio::test]
    async fn the_guard_notes_a_reproduced_move_and_flags_an_unverified_one() {
        let note = "원값 +17.91% 는 역대 최대 일간 변동(±12.0%)을 넘지만 KIS 일봉 캐시가 같은 값을 재현(기준종가 5593.56 · 캐시 최신 20261012) — 같은 KIS 원천이라 독립 검증은 아님";
        let composite = json!({"code": "0001", "name": "종합", "current": 6595.45,
            "change": 1001.89, "change_pct": 17.91, "suspect": false, "suspect_reason": null,
            "plausibility_note": note, "cross_check": "PASS"});
        let unverified = |code: &str, name: &str, current: f64, change: f64, pct: f64| {
            json!({"code": code, "name": name, "current": current, "change": change,
                   "change_pct": pct, "suspect": true,
                   "suspect_reason": format!(
                       "등락률 타당성 실패 — 원값 +{pct:.2}%(지수 {current:.2}): 역대 최대 일간 변동(±12.0%) 초과 · 교차검증 UNKNOWN(이 지수의 일봉 캐시 축 없음(캐시는 코스피·코스닥 종합만 보관)). 원값 보존"),
                   "plausibility_note": null, "cross_check": "UNKNOWN"})
        };
        let sectors = json!({
            "rt_cd": "0",
            "output2": [
                sector_row("0001", "종합", "6595.45", "1001.89", "17.91", "2"),
                sector_row("0027", "전기·전자", "5000.00", "1046.00", "26.53", "2"),
                sector_row("0005", "음식료", "1500.50", "30.01", "2.00", "5"),
                sector_row("0006", "섬유", "900.00", "10.00", "1.00", "9"),
                sector_row("0007", "종이", "abc", "10.00", "1.00", "2"),
                "junk",
                sector_row("0008", "  ", "800.00", "5.00", "0.60", "2"),
                sector_row("0009", "", "800.00", "5.00", "0.60", "2"),
            ],
        });
        let (value, _) = run(
            "guard",
            IN_SESSION,
            answers(
                json!({"rt_cd": "0", "output1": {},
                       "output2": row("0001", "종합", "6595.45", "1001.89", "17.91", "2"),
                       "output3": row("2001", "KOSPI200", "1255.00", "209.00", "19.98", "2")}),
                json!({"rt_cd": "0",
                       "output1": row("1001", "", "719.76", "74.98", "11.63", "2")}),
                sectors,
            ),
            &[
                (
                    "kospi_index_history.json",
                    cache_text(&[
                        ("20261008", Some(5400.0)),
                        ("20261009", Some(5593.56)),
                        ("20261012", Some(6595.45)),
                    ]),
                ),
                (
                    "kosdaq_index_history.json",
                    cache_text(&[
                        ("20261008", Some(700.0)),
                        ("20261009", Some(644.78)),
                        ("20261012", Some(719.76)),
                    ]),
                ),
            ],
            None,
        )
        .await;
        assert_json_eq(
            &value,
            &json!({
                "index": live(vec![
                    composite.clone(),
                    unverified("2001", "KOSPI200", 1255.0, 209.0, 19.98),
                ], IN_SESSION),
                "kosdaq": live(vec![quote("1001", "코스닥 종합", 719.76, 74.98, 11.63, "PASS")],
                               IN_SESSION),
                "sectors": live(vec![
                    composite,
                    unverified("0027", "전기·전자", 5000.0, 1046.0, 26.53),
                    quote("0005", "음식료", 1500.5, -30.01, -2.0, "UNKNOWN"),
                ], IN_SESSION),
            }),
        );
    }

    /// Harness cases `guard_fail_stale`, `guard_damaged`, `guard_no_cache_list`: a cache none of
    /// whose closes reproduces the move is `FAIL` and `suspect` (alone and with the range
    /// reason); a stale cache stays `UNKNOWN`; a damaged file, a foreign version, a list
    /// document and an absent file each say what they are in the reason of an out-of-range row.
    #[tokio::test]
    async fn the_guard_says_why_it_could_not_verify() {
        let (value, _) = run(
            "failstale",
            IN_SESSION,
            answers(
                index_ok(),
                json!({"rt_cd": "0", "output1": row("1001", "코스닥", "753.34", "3.70", "0.49", "2")}),
                json!({"rt_cd": "0", "output2": [
                    sector_row("0001", "종합", "6747.95", "231.68", "13.50", "2")]}),
            ),
            &[
                (
                    "kospi_index_history.json",
                    cache_text(&[
                        ("20261008", Some(6100.0)),
                        ("20261009", Some(6200.0)),
                        ("20261012", Some(6300.0)),
                    ]),
                ),
                (
                    "kosdaq_index_history.json",
                    cache_text(&[("20261001", Some(749.64))]),
                ),
            ],
            None,
        )
        .await;
        let tried = "일봉 캐시 최근 종가 6300.00→+7.11%·6200.00→+8.84%·6100.00→+10.62% 어느 것으로도 재현 불가";
        assert_eq!(
            value["index"]["rows"][0]["suspect_reason"],
            format!(
                "등락률 타당성 실패 — 원값 +3.56%(지수 6747.95): 일봉 캐시 교차검증 실패({tried}). 원값 보존"
            )
        );
        assert_eq!(value["index"]["rows"][0]["cross_check"], "FAIL");
        assert_eq!(value["index"]["rows"][1]["cross_check"], "UNKNOWN");
        assert_eq!(value["kosdaq"]["rows"][0]["cross_check"], "UNKNOWN");
        assert_eq!(value["kosdaq"]["rows"][0]["suspect"], false);
        assert_eq!(
            value["sectors"]["rows"][0]["suspect_reason"],
            format!(
                "등락률 타당성 실패 — 원값 +13.50%(지수 6747.95): 일봉 캐시 교차검증 실패({tried}) · 역대 최대 일간 변동(±12.0%) 초과. 원값 보존"
            )
        );

        let moved = |ctrt: &str, sign: &str| json!({"rt_cd": "0", "output1": row("1001", "코스닥", "753.34", "100.00", ctrt, sign)});
        let big_index = json!({"rt_cd": "0", "output1": {},
                               "output2": row("0001", "종합", "6747.95", "900.00", "15.40", "2")});
        let (value, _) = run(
            "damaged",
            IN_SESSION,
            answers(big_index.clone(), moved("15.30", "5"), sectors_ok()),
            &[
                ("kospi_index_history.json", "{not json".to_owned()),
                (
                    "kosdaq_index_history.json",
                    json!({"version": 2, "bars": {}}).to_string(),
                ),
            ],
            None,
        )
        .await;
        assert_eq!(
            value["index"]["rows"][0]["suspect_reason"],
            "등락률 타당성 실패 — 원값 +15.40%(지수 6747.95): 역대 최대 일간 변동(±12.0%) 초과 · 교차검증 UNKNOWN(KOSPI 일봉 캐시 판독 실패(JSONDecodeError) — 교차검증 보류). 원값 보존"
        );
        assert_eq!(
            value["kosdaq"]["rows"][0]["suspect_reason"],
            "등락률 타당성 실패 — 원값 -15.30%(지수 753.34): 역대 최대 일간 변동(±12.0%) 초과 · 교차검증 UNKNOWN(KOSDAQ 일봉 캐시에 유효 완료봉 없음(warmup 미실행) — 교차검증 보류). 원값 보존"
        );

        let (value, _) = run(
            "nocachelist",
            IN_SESSION,
            answers(big_index, moved("15.30", "5"), sectors_ok()),
            &[("kosdaq_index_history.json", "[1, 2]".to_owned())],
            None,
        )
        .await;
        assert_eq!(
            value["index"]["rows"][0]["suspect_reason"],
            "등락률 타당성 실패 — 원값 +15.40%(지수 6747.95): 역대 최대 일간 변동(±12.0%) 초과 · 교차검증 UNKNOWN(KOSPI 일봉 캐시에 유효 완료봉 없음(warmup 미실행) — 교차검증 보류). 원값 보존"
        );
        assert_eq!(
            value["kosdaq"]["rows"][0]["suspect_reason"],
            "등락률 타당성 실패 — 원값 -15.30%(지수 753.34): 역대 최대 일간 변동(±12.0%) 초과 · 교차검증 UNKNOWN(KOSDAQ 교차검증 기준 조회 실패(AttributeError) — 판정 보류). 원값 보존"
        );
    }

    /// Harness cases `failed`, `failed_shapes`, `failed_all`: a failed call blanks only its block
    /// and names `KisApiError` (the three sentences differ per call); an answer without usable
    /// rows counts `rt_cd` (`None` when absent); an answer that is no object is a shape error.
    #[tokio::test]
    async fn a_failed_call_blanks_its_block_and_says_why() {
        let (value, made) = run(
            "failed",
            IN_SESSION,
            vec![
                (
                    KOSDAQ_KEY,
                    json!({"rt_cd": "0", "output1": {},
                    "output2": [sector_row("0001", "종합", "6747.95", "231.68", "3.56", "2")]}),
                ),
                (SECTOR_KEY, json!({"rt_cd": "0", "output2": "x"})),
            ],
            &[],
            None,
        )
        .await;
        assert_json_eq(
            &value,
            &json!({
                "index": blank("KIS 실시간 지수 조회 실패(KisApiError)."),
                "kosdaq": blank("KIS 종합지수 응답에 사용 가능한 행 없음(rt_cd=0)."),
                "sectors": blank("KIS 업종 시세 응답에 사용 가능한 행 없음(rt_cd=0)."),
            }),
        );
        assert_eq!(made, [IDX_KEY, KOSDAQ_KEY, SECTOR_KEY]);

        let (value, _) = run(
            "shapes",
            IN_SESSION,
            vec![
                (IDX_KEY, json!({"output2": {}, "output3": null})),
                (KOSDAQ_KEY, json!([1, 2])),
                (SECTOR_KEY, json!(["x"])),
            ],
            &[],
            None,
        )
        .await;
        assert_json_eq(
            &value,
            &json!({
                "index": blank("KIS 실시간 지수 응답에 사용 가능한 행 없음(rt_cd=None)."),
                "kosdaq": blank("KIS 종합지수 응답 형식 오류."),
                "sectors": blank("KIS 업종 시세 응답 형식 오류."),
            }),
        );

        let (value, _) = run("allfailed", IN_SESSION, Vec::new(), &[], None).await;
        assert_json_eq(
            &value,
            &json!({
                "index": blank("KIS 실시간 지수 조회 실패(KisApiError)."),
                "kosdaq": blank("KIS 종합지수 조회 실패(KisApiError)."),
                "sectors": blank("KIS 업종 시세 조회 실패(KisApiError)."),
            }),
        );
        // Off session a failed block is no reset (its rows are empty): kept as it is.
        let (off, _) = run("allfailedoff", OFF_SESSION, Vec::new(), &[], None).await;
        assert_json_eq(&off, &value);
    }

    /// The daily block the repair builds (harness case `off_daily`).
    fn daily(code: &str, name: &str, current: f64, change: f64, pct: f64) -> Value {
        json!({
            "rows": [{"code": code, "name": name, "current": current, "change": change,
                      "change_pct": pct, "suspect": false, "suspect_reason": null,
                      "plausibility_note": "장마감 후 KIS 완료 일봉 2개로 전일대비를 재계산했습니다."}],
            "fetched_at_utc": "2026-10-13T09:30:00+00:00", "source": "kis_daily_close",
            "data_date": "2026-10-13", "basis": "COMPLETED_DAILY_BAR",
            "reset_reason": RESET_TEXT, "blank_reason": null,
        })
    }

    /// The reset blank of an index or KOSDAQ block.
    fn reset_no_daily() -> Value {
        json!({"rows": [], "fetched_at_utc": null, "source": "kis_daily_close",
               "blank_reason": "장마감 후 0 초기화 감지 · 동일 완료 일봉 미확보",
               "reset_reason": RESET_TEXT})
    }

    /// The reset blank of the sector block.
    fn reset_no_sectors() -> Value {
        json!({"rows": [], "fetched_at_utc": null, "source": "kis",
               "blank_reason": "장마감 후 0 초기화 감지 · 같은 종가의 마지막 업종 포착값 미확보",
               "reset_reason": RESET_TEXT})
    }

    /// Harness cases `off_daily`, `off_daily_one_bar`: off session the pre-open reset is replaced
    /// — index and KOSDAQ — by the cache's last two closes (any live level), the move rounded to
    /// 2 and the block observed at the file's mtime, dated by the last bar; the sectors, with no
    /// prior, are the reset blank. One bar (or one bar and a `null`) is no move.
    #[tokio::test]
    async fn the_reset_is_repaired_from_the_completed_daily_cache() {
        let (value, _) = run(
            "offdaily",
            OFF_SESSION,
            reset(),
            &[
                (
                    "kospi_index_history.json",
                    cache_text(&[
                        ("20261009", Some(6480.00)),
                        ("20261012", Some(6516.27)),
                        ("20261013", Some(6747.95)),
                    ]),
                ),
                (
                    "kosdaq_index_history.json",
                    cache_text(&[("20261012", Some(749.64)), ("20261013", Some(753.34))]),
                ),
            ],
            None,
        )
        .await;
        assert_json_eq(
            &value,
            &json!({
                "index": daily("0001", "종합", 6747.95, 231.68, 3.56),
                "kosdaq": daily("", "코스닥 종합", 753.34, 3.7, 0.49),
                "sectors": reset_no_sectors(),
            }),
        );

        let (value, _) = run(
            "onebar",
            OFF_SESSION,
            reset(),
            &[
                (
                    "kospi_index_history.json",
                    cache_text(&[("20261013", Some(6747.95))]),
                ),
                (
                    "kosdaq_index_history.json",
                    cache_text(&[("20261012", None), ("20261013", Some(753.34))]),
                ),
            ],
            None,
        )
        .await;
        assert_json_eq(
            &value,
            &json!({"index": reset_no_daily(), "kosdaq": reset_no_daily(),
                    "sectors": reset_no_sectors()}),
        );
    }

    /// Harness cases `off_prior`, `off_prior_sectors_moved`: with no daily cache the stored
    /// block at the same level and holding a move is carried (`LAST_MEANINGFUL_CAPTURE`, its own
    /// times and verdicts kept); a sector block stored at another level is not.
    #[tokio::test]
    async fn the_reset_is_repaired_from_a_meaningful_prior() {
        let prior = in_session_expected();
        let (value, _) = run("offprior", OFF_SESSION, reset(), &[], Some(&prior)).await;
        let mut expected = prior.clone();
        for key in ["index", "kosdaq", "sectors"] {
            expected[key]["basis"] = json!("LAST_MEANINGFUL_CAPTURE");
            expected[key]["reset_reason"] = json!(RESET_TEXT);
        }
        assert_json_eq(&value, &expected);

        let mut moved = prior.clone();
        if let Some(rows) = moved["sectors"]["rows"].as_array_mut() {
            for row in rows {
                let current = row["current"].as_f64().unwrap_or(0.0);
                row["current"] = json!(current + 100.0);
            }
        }
        let (value, _) = run("offmoved", OFF_SESSION, reset(), &[], Some(&moved)).await;
        expected["sectors"] = reset_no_sectors();
        assert_json_eq(&value, &expected);
    }

    /// Harness cases `off_reset_blank`, `off_reset_blank_zero_prior`, `off_reset_blank_list_prior`,
    /// `off_nonzero`: with neither source the reset blanks stand (a prior holding no move, a
    /// block that is no mapping, a prior that is no mapping are no source); a live answer that is
    /// not a reset is left as KIS sent it.
    #[tokio::test]
    async fn neither_source_is_the_reset_blank_and_a_real_move_is_kept() {
        let blanks = json!({"index": reset_no_daily(), "kosdaq": reset_no_daily(),
                            "sectors": reset_no_sectors()});
        let (value, _) = run("resetblank", OFF_SESSION, reset(), &[], None).await;
        assert_json_eq(&value, &blanks);

        let zero_prior = json!({
            "index": {"rows": [{"code": "0001", "name": "종합", "current": 6747.95,
                                "change": 0.0, "change_pct": 0.0}],
                      "fetched_at_utc": "2026-10-13T05:00:00+00:00"},
            "kosdaq": "not a block",
            "sectors": {"rows": []},
        });
        let (value, _) = run("zeroprior", OFF_SESSION, reset(), &[], Some(&zero_prior)).await;
        assert_json_eq(&value, &blanks);
        let (value, _) = run("listprior", OFF_SESSION, reset(), &[], Some(&json!([1, 2]))).await;
        assert_json_eq(&value, &blanks);

        let (value, _) = run(
            "nonzero",
            OFF_SESSION,
            answers(index_ok(), kosdaq_ok(), sectors_ok()),
            &[],
            None,
        )
        .await;
        let at = "2026-10-13T10:00:07.250000+00:00";
        assert_json_eq(
            &value,
            &json!({
                "index": live(vec![
                    quote("0001", "종합", 6747.95, 231.68, 3.56, "UNKNOWN"),
                    quote("2001", "KOSPI200", 1073.39, 40.87, 3.96, "UNKNOWN"),
                ], at),
                "kosdaq": live(vec![quote("None", "None", 753.34, 3.7, 0.49, "UNKNOWN")], at),
                "sectors": live(vec![
                    quote("0001", "종합", 6747.95, 231.68, 3.56, "UNKNOWN"),
                    quote("0002", "대형주", 7418.35, 271.13, 3.79, "UNKNOWN"),
                    quote("0003", "중형주", 3774.53, 32.23, 0.86, "UNKNOWN"),
                ], at),
            }),
        );
    }

    /// Harness cases `kis_absent`, `kis_absent_off`: without a quote client the three blocks are
    /// Python's credential-absent blank at any hour (no repair), whatever the reason the client
    /// is missing, and no call is made; [`kr_index_blank`] is the same value.
    #[tokio::test]
    async fn without_a_quote_client_the_credential_blank() {
        let reason = "KIS quote 자격증명 부재 — 실시간 지수 조회 불가(KRX 지수 일봉은 완료봉)";
        let expected = json!({"index": blank(reason), "kosdaq": blank(reason),
                              "sectors": blank(reason)});
        assert_json_eq(&kr_index_blank(reason), &expected);
        for (tag, now) in [("absent", IN_SESSION), ("absentoff", OFF_SESSION)] {
            let temp = Temp::new(tag);
            let mut ctx = context(
                FakeHttp::default(),
                Err("quote credentials not configured (--env-file not given)".into()),
                temp.state(),
                now,
            );
            assert_json_eq(&kr_index_live(&mut ctx, None).await, &expected);
            let made = ctx.http.calls.lock().map(|c| c.clone()).unwrap_or_default();
            assert!(made.is_empty());
        }
    }

    /// Harness cases `sat_in_hours`, `edge_0859`, `edge_0900`, `edge_1539`, `edge_1540`: the
    /// change window is a weekday 09:00 ≤ KST < 15:40 — a reset answer is kept inside it and
    /// repaired outside; Saturday 10:00 is outside. With a session table (the seam) a closed
    /// weekday is outside, an open one inside, a date the table does not cover the weekday rule.
    #[tokio::test]
    async fn the_change_window_is_the_trading_day_between_0900_and_1540() {
        let blanks = json!({"index": reset_no_daily(), "kosdaq": reset_no_daily(),
                            "sectors": reset_no_sectors()});
        for (tag, now, inside) in [
            ("sat", "2026-10-17T01:00:07.250000+00:00", false),
            ("e0859", "2026-10-12T23:59:59+00:00", false),
            ("e0900", "2026-10-13T00:00:00+00:00", true),
            ("e1539", "2026-10-13T06:39:59+00:00", true),
            ("e1540", "2026-10-13T06:40:00+00:00", false),
        ] {
            let (value, _) = run(tag, now, reset(), &[], None).await;
            if inside {
                assert_json_eq(&value["index"]["rows"][0]["change"], &json!(0.0));
                assert_eq!(value["index"]["fetched_at_utc"], now);
            } else {
                assert_json_eq(&value, &blanks);
            }
        }

        let day = |text: &str| NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date");
        let table = TradingDaySet::kr(
            BTreeSet::from([day("2026-10-12"), day("2026-10-14")]),
            (day("2026-10-12"), day("2026-10-14")),
            "desk-test",
        )
        .expect("a session table");
        let covered: &(dyn TradingDayVerdict + Sync) = &table;
        let at = parse_iso(IN_SESSION).expect("a fixed instant");
        // Tuesday 2026-10-13 is a closed day of the table: outside the window.
        assert!(!krx_index_change_window(at, Some(covered)));
        assert!(krx_index_change_window(at, None));
        // Wednesday is open on the table: inside at 10:00, outside at 16:00.
        let wed = parse_iso("2026-10-14T01:00:00+00:00").expect("a fixed instant");
        assert!(krx_index_change_window(wed, Some(covered)));
        let late = parse_iso("2026-10-14T07:00:00+00:00").expect("a fixed instant");
        assert!(!krx_index_change_window(late, Some(covered)));
        // Thursday is outside the table's range: the weekday rule.
        let thu = parse_iso("2026-10-15T01:00:00+00:00").expect("a fixed instant");
        assert!(krx_index_change_window(thu, Some(covered)));

        // The seam end to end: the closed weekday's reset answer is repaired.
        let temp = Temp::new("table");
        let kis = ScriptedKis {
            answers: reset()
                .into_iter()
                .map(|(key, answer)| (key.to_owned(), answer))
                .collect(),
            ..ScriptedKis::default()
        };
        let mut ctx = context(FakeHttp::default(), Ok(kis), temp.state(), IN_SESSION);
        let value = kr_index_live_with_calendar(&mut ctx, None, Some(covered)).await;
        assert_json_eq(&value, &blanks);
    }

    /// The stored `kr_calendar` row (`build_kr_calendar`'s `xkrx_holidays.v1`) is the window's
    /// holiday table: an ad-hoc closure is closed even outside the bounds, a listed weekday closed,
    /// a listed weekend day open, any other day inside the bounds by its weekday, a day outside
    /// them unknown; a row that is not `OBSERVED`, of another schema or without bounds is no
    /// table. Measured with Python on 2026-10-14: this rule over the real row
    /// (`build_kr_calendar(xkrx_calendar_or_none())`) and `_calendar_verdict` of the XKRX
    /// calendar gave the same trading-day verdict on every day of its bounds ± 40 days (7,749
    /// days), and `_kr_index_live` with the real calendar repaired the reset of 2026-10-09
    /// 10:00 KST (한글날), which the weekday rule keeps.
    #[tokio::test]
    async fn the_stored_kr_calendar_row_is_the_window_table() {
        let row = json!({
            "schema": "xkrx_holidays.v1", "status": "OBSERVED",
            "first_session": "2026-01-02", "last_session": "2026-12-30",
            "closed_weekdays": ["2026-10-09", "2026-10-9x"],
            "open_weekend_days": ["2026-10-17"],
            "ad_hoc_closures": ["2026-06-03", "2027-07-19"],
            "blank_reason": null,
        });
        let table = KrHolidayTable::from_observation(&row).expect("an observed table");
        let day = |text: &str| NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date");
        // Friday 10-09 listed closed, Tuesday 10-13 open, Saturday 10-17 listed open, Sunday
        // 10-18 closed, the ad-hoc closure of Wednesday 06-03 closed.
        assert_eq!(table.is_open_day(day("2026-10-09")), Some(false));
        assert_eq!(table.is_open_day(day("2026-10-13")), Some(true));
        assert_eq!(table.is_open_day(day("2026-10-17")), Some(true));
        assert_eq!(table.is_open_day(day("2026-10-18")), Some(false));
        assert_eq!(table.is_open_day(day("2026-06-03")), Some(false));
        // Outside the bounds an ad-hoc closure is still closed; any other day is unknown.
        assert_eq!(table.is_open_day(day("2027-07-19")), Some(false));
        assert_eq!(table.is_open_day(day("2027-07-20")), None);
        assert_eq!(table.is_open_day(day("2026-01-01")), None);
        let mut no_table = Vec::new();
        for (key, value) in [
            ("status", json!("UNAVAILABLE")),
            ("schema", json!("xkrx_holidays.v2")),
            ("first_session", Value::Null),
            ("last_session", json!("20261230")),
        ] {
            let mut other = row.clone();
            other[key] = value;
            no_table.push(other);
        }
        no_table.push(json!([1, 2]));
        for other in &no_table {
            assert!(KrHolidayTable::from_observation(other).is_none(), "{other}");
        }

        // End to end: the holiday's 10:00:07 KST reset answer is repaired with the table and
        // kept by the weekday rule.
        let blanks = json!({"index": reset_no_daily(), "kosdaq": reset_no_daily(),
                            "sectors": reset_no_sectors()});
        let temp = Temp::new("holiday");
        let kis = ScriptedKis {
            answers: reset()
                .into_iter()
                .map(|(key, answer)| (key.to_owned(), answer))
                .collect(),
            ..ScriptedKis::default()
        };
        let mut ctx = context(FakeHttp::default(), Ok(kis), temp.state(), HOLIDAY);
        let calendar: &(dyn TradingDayVerdict + Sync) = &table;
        let value = kr_index_live_with_calendar(&mut ctx, None, Some(calendar)).await;
        assert_json_eq(&value, &blanks);
        let (value, _) = run("holidayweekday", HOLIDAY, reset(), &[], None).await;
        assert_json_eq(&value["index"]["rows"][0]["change"], &json!(0.0));
        assert_eq!(value["index"]["fetched_at_utc"], HOLIDAY);
    }

    /// Harness case `odd`: Python's value rules on odd rows — `str()` of name, code and sign
    /// (`" 2 "` stripped, a number `2` is `"2"`, `4.0` is not a sign, `None` is the text `None`),
    /// `float()` of the numbers (commas dropped, `"1_0"`, `"1e2"`, padding), a JSON number as
    /// itself, `true`, `nan`, `inf`, a non-positive price, a missing change field and non-object
    /// rows dropped, a flat sign zeroing the change, the sign applied to `abs` (`-0.0` kept).
    #[tokio::test]
    async fn python_value_rules_on_odd_rows() {
        let odd = vec![
            sector_row("0001", "  대형주  ", "6,747.95", "231.68", "3.56", " 2 "),
            sector_row("0002", "하락", "1000.00", "-25.00", "-2.44", "5"),
            sector_row("0003", "보합", "1000.00", "5.00", "0.50", "3"),
            sector_row("0004", "상한", "1000.00", "50.00", "5.26", "1"),
            sector_row("0005", "하한", "1000.00", "50.00", "5.00", "4"),
            json!({"bstp_cls_code": 1, "hts_kor_isnm": 0, "bstp_nmix_prpr": 100,
                   "bstp_nmix_prdy_vrss": 1.5, "bstp_nmix_prdy_ctrt": 1, "prdy_vrss_sign": 2}),
            json!({"bstp_cls_code": null, "hts_kor_isnm": 1.5, "bstp_nmix_prpr": "1e2",
                   "bstp_nmix_prdy_vrss": "1_0", "bstp_nmix_prdy_ctrt": "0.5",
                   "prdy_vrss_sign": "2"}),
            json!({"hts_kor_isnm": ["a", 1], "bstp_nmix_prpr": "50", "bstp_nmix_prdy_vrss": "1",
                   "bstp_nmix_prdy_ctrt": "1", "prdy_vrss_sign": "2"}),
            json!({"bstp_cls_code": "0010", "hts_kor_isnm": "bool", "bstp_nmix_prpr": true,
                   "bstp_nmix_prdy_vrss": "1", "bstp_nmix_prdy_ctrt": "1", "prdy_vrss_sign": "2"}),
            sector_row("0011", "nan", "nan", "1", "1", "2"),
            sector_row("0012", "inf", "inf", "1", "1", "2"),
            sector_row("0013", "neg", "-5", "1", "1", "2"),
            sector_row("0014", "zero", "0", "1", "1", "2"),
            json!({"bstp_cls_code": "0015", "hts_kor_isnm": "nochange", "bstp_nmix_prpr": "10",
                   "bstp_nmix_prdy_vrss": null, "bstp_nmix_prdy_ctrt": "1",
                   "prdy_vrss_sign": "2"}),
            sector_row("0016", "nanpct", "10", "1", "nan", "2"),
            sector_row("0017", "infchg", "10", "-inf", "1", "2"),
            json!({"bstp_cls_code": "0018", "hts_kor_isnm": "nosign", "bstp_nmix_prpr": "10",
                   "bstp_nmix_prdy_vrss": "1", "bstp_nmix_prdy_ctrt": "1"}),
            json!({"bstp_cls_code": "0019", "hts_kor_isnm": "nonesign", "bstp_nmix_prpr": "10",
                   "bstp_nmix_prdy_vrss": "1", "bstp_nmix_prdy_ctrt": "1", "prdy_vrss_sign": null}),
            json!({"bstp_cls_code": "0020", "hts_kor_isnm": "floatsign", "bstp_nmix_prpr": "10",
                   "bstp_nmix_prdy_vrss": "1", "bstp_nmix_prdy_ctrt": "1", "prdy_vrss_sign": 4.0}),
            sector_row("0021", "unicode", "10", "1", "1", "２"),
            sector_row("0022", "sp", " 12 ", " 1 ", " 1 ", "2"),
            sector_row("0023", "tiny", "1e-5", "1e-5", "1e-5", "5"),
            sector_row("0024", "zerochg", "10", "0", "0", "5"),
            json!(["list"]),
            Value::Null,
        ];
        let (value, _) = run(
            "odd",
            IN_SESSION,
            answers(
                index_ok(),
                kosdaq_ok(),
                json!({"rt_cd": "0", "output2": odd}),
            ),
            &[],
            None,
        )
        .await;
        let cross = "UNKNOWN";
        assert_json_eq(
            &value["sectors"],
            &live(
                vec![
                    quote("0001", "대형주", 6747.95, 231.68, 3.56, cross),
                    quote("0002", "하락", 1000.0, -25.0, -2.44, cross),
                    quote("0003", "보합", 1000.0, 0.0, 0.0, cross),
                    quote("0004", "상한", 1000.0, 50.0, 5.26, cross),
                    quote("0005", "하한", 1000.0, -50.0, -5.0, cross),
                    quote("1", "0", 100.0, 1.5, 1.0, cross),
                    quote("None", "1.5", 100.0, 10.0, 0.5, cross),
                    quote("", "['a', 1]", 50.0, 1.0, 1.0, cross),
                    quote("0022", "sp", 12.0, 1.0, 1.0, cross),
                    quote("0023", "tiny", 1e-5, -1e-5, -1e-5, cross),
                    quote("0024", "zerochg", 10.0, -0.0, -0.0, cross),
                ],
                IN_SESSION,
            ),
        );
        let last = value["sectors"]["rows"][10]["change"]
            .as_f64()
            .unwrap_or(1.0);
        assert!(
            last == 0.0 && last.is_sign_negative(),
            "Python's -abs(0.0) is -0.0"
        );
    }

    /// Harness case `cap`: a block keeps its first 40 rows.
    #[tokio::test]
    async fn a_block_keeps_forty_rows() {
        let many: Vec<Value> = (0..45)
            .map(|i| {
                sector_row(
                    &format!("{:04}", 1000 + i),
                    &format!("업종{i}"),
                    &format!("{}.00", 100 + i),
                    "1.00",
                    "1.00",
                    "2",
                )
            })
            .collect();
        let (value, _) = run(
            "cap",
            IN_SESSION,
            answers(
                index_ok(),
                kosdaq_ok(),
                json!({"rt_cd": "0", "output2": many}),
            ),
            &[],
            None,
        )
        .await;
        let rows = value["sectors"]["rows"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(rows.len(), 40);
        assert_eq!(rows[39]["name"], "업종39");
    }

    /// Harness case `off_damaged` (Python raises `JSONDecodeError` out of `_kr_index_live`, so it
    /// publishes nothing): here the damaged KOSPI cache is named — in a reset blank's reason and
    /// in `daily_block_error` — while the KOSDAQ block, whose cache is absent, is plain; a
    /// meaningful prior stands in and carries the same key. A cache whose last two closes make a
    /// non-finite move (Python publishes `inf` and its store refuses the row) is named the same
    /// way, never a bare `null`.
    #[tokio::test]
    async fn a_cache_the_move_cannot_come_from_is_named() {
        let fault = "KOSPI 일봉 캐시 판독 실패(JSONDecodeError)";
        let (value, _) = run(
            "offdamaged",
            OFF_SESSION,
            reset(),
            &[("kospi_index_history.json", "{not json".to_owned())],
            None,
        )
        .await;
        let mut named = reset_no_daily();
        named["blank_reason"] = json!(format!(
            "장마감 후 0 초기화 감지 · 동일 완료 일봉 미확보 · {fault}"
        ));
        named["daily_block_error"] = json!(fault);
        assert_json_eq(
            &value,
            &json!({"index": named, "kosdaq": reset_no_daily(), "sectors": reset_no_sectors()}),
        );

        let prior = in_session_expected();
        let (value, _) = run(
            "offdamagedprior",
            OFF_SESSION,
            reset(),
            &[("kospi_index_history.json", "{not json".to_owned())],
            Some(&prior),
        )
        .await;
        assert_eq!(value["index"]["basis"], "LAST_MEANINGFUL_CAPTURE");
        assert_eq!(value["index"]["daily_block_error"], fault);
        assert!(value["kosdaq"].get("daily_block_error").is_none());

        let tiny = json!({"version": 1, "bars": {
            "20261012": [1e-320, 1e-320, 1e-320, 1e-320],
            "20261013": [6742.95, 6752.95, 6737.95, 6747.95]}})
        .to_string();
        let (value, _) = run(
            "nonfinite",
            OFF_SESSION,
            reset(),
            &[("kospi_index_history.json", tiny)],
            None,
        )
        .await;
        assert_eq!(
            value["index"]["daily_block_error"],
            "KOSPI 완료 일봉 등락률 비유한(전일 종가 1e-320 가 0 에 가까움)"
        );
        assert_eq!(value["index"]["rows"], json!([]));
    }

    /// A cache that cannot be read is named as Python's `read_json` named it: on Windows a
    /// permission denial or a sharing / lock violation (`winerror` 5, 32, 33) is contention,
    /// retried and then `TransientAccessError` (measured with Python on 2026-10-14: a directory at
    /// the cache path took 0.34 s and said `KOSPI 일봉 캐시 판독 실패(TransientAccessError) —
    /// 교차검증 보류`); elsewhere a denial is `PermissionError`.
    #[test]
    fn an_unreadable_cache_is_named_as_python_named_it() {
        use std::io::{Error, ErrorKind};
        let denied = Error::from(ErrorKind::PermissionDenied);
        let expected = if cfg!(windows) {
            "TransientAccessError"
        } else {
            "PermissionError"
        };
        assert_eq!(os_error_name(&denied), expected);
        if cfg!(windows) {
            for code in [5, 32, 33] {
                assert_eq!(
                    os_error_name(&Error::from_raw_os_error(code)),
                    "TransientAccessError"
                );
            }
        }
        assert_eq!(os_error_name(&Error::from(ErrorKind::Other)), "OSError");

        let temp = Temp::new("dircache");
        std::fs::create_dir_all(temp.state().join("kospi_index_history.json"))
            .expect("a directory at the cache path");
        let today = NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date");
        let reason = daily_close_reference("KOSPI", &temp.state(), today)
            .unknown_reason
            .unwrap_or_default();
        assert!(
            reason.starts_with("KOSPI 일봉 캐시 판독 실패(")
                && reason.ends_with(") — 교차검증 보류"),
            "{reason}"
        );
    }

    /// `kis_error_name`: a token failure is `KisAuthError`, every other failure `KisApiError`.
    #[test]
    fn the_exception_names() {
        let token = StreamError::Rest {
            reason: "token issuance refused: HTTP 403 msg_cd=EGW00133".into(),
        };
        let call = StreamError::Rest {
            reason: "FHMIF10000000: HTTP 500".into(),
        };
        assert_eq!(kis_error_name(&token), "KisAuthError");
        assert_eq!(kis_error_name(&call), "KisApiError");
    }

    /// `_same_index_level` / `math.isclose(rel_tol=1e-7, abs_tol=0.02)`: the first common row
    /// decides; a key falls back from code to name to the empty text; a non-number level never
    /// decides.
    #[test]
    fn the_same_level_rule() {
        let block = |rows: Value| json!({"rows": rows});
        let a = block(json!([{"code": "0001", "current": 100.0}, {"name": "x", "current": 5}]));
        let near = block(json!([{"code": "0001", "current": 100.02}]));
        let far = block(json!([{"code": "0001", "current": 100.03}]));
        assert!(same_index_level(&a, &near));
        assert!(!same_index_level(&a, &far));
        // No common key, an unusable level on the common key, a rows that is no list.
        assert!(!same_index_level(
            &a,
            &block(json!([{"code": "9", "current": 100.0}]))
        ));
        assert!(!same_index_level(
            &a,
            &block(json!([{"code": "0001", "current": "n/a"}]))
        ));
        assert!(!same_index_level(&a, &json!({"rows": 3})));
        // The name stands in for a missing code; a string level is read by `float()`.
        let by_name = block(json!([{"name": "x", "current": "5.0"}]));
        assert!(same_index_level(&a, &by_name));
        assert!(isclose(1e9, 1e9 + 100.0));
        assert!(!isclose(1e9, 1e9 + 101.0));
    }
}
