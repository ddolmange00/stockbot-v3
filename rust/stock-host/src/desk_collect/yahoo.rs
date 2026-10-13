//! The Yahoo chart axes: the US index futures (`live_axes._us_futures_live`), USD/KRW
//! (`live_axes._fx_live`), and the quote read every Yahoo-sourced row shares
//! (`stockbot/markets/kr/sources/night_market.py` `fetch_yahoo_quotes`: futures, GDRs, FX, VIX).
//!
//! One quote = the v8 chart's `meta` of `interval=1m&range=1d`: the current price
//! (`regularMarketPrice`), the previous close (`chartPreviousClose`, else `previousClose`), the
//! change in percent (rounded to 2, as Python `round`), and `market_time_utc` = the exchange's
//! last trade time (`regularMarketTime`) — not the fetch time, so an old value never reads as a
//! fresh one. A symbol without a finite price is skipped; any failed call fails the whole read
//! (the caller's fail-soft decides what that means).

use std::time::Duration;

use serde_json::{Map, Value, json};
use stock_stream::public_http::PublicHttpError;
use stock_stream::tape::QuoteApi;

use super::{DeskContext, PublicJson};
use crate::legacy_import::desk_projection::pyv::{float_value, from_timestamp, isoformat_utc};
use crate::legacy_import::py::py_round;

/// `night_market.YAHOO_CHART_URL` (the symbol goes in the path).
pub const YAHOO_CHART_URL: &str = "https://query1.finance.yahoo.com/v8/finance/chart/";
/// `YAHOO_QUOTE_TIMEOUT_SEC`.
pub const YAHOO_QUOTE_TIMEOUT: Duration = Duration::from_millis(2_500);
/// The agent the Python reads send (`User-Agent: Mozilla/5.0`).
pub const YAHOO_USER_AGENT: &str = "Mozilla/5.0";
/// `live_axes._US_FUTURES_TTL_SEC`.
pub const US_FUTURES_TTL_SECS: f64 = 90.0;
/// `live_axes._FX_TTL_SEC`.
pub const FX_TTL_SECS: f64 = 90.0;
/// `live_axes._US_FUTURES_SYMBOLS`.
pub const US_FUTURES_SYMBOLS: [(&str, &str); 2] =
    [("ES=F", "S&P500 선물"), ("NQ=F", "나스닥100 선물")];
/// `night_market.USDKRW_YAHOO_SYMBOL`.
pub const USDKRW_YAHOO_SYMBOL: &str = "KRW=X";

/// `night_market._to_float` → `_finite`: `str(value).replace(",", "").strip()` parsed by
/// `float()`, kept when finite. A JSON number is itself; a `bool` is refused (`float("True")`
/// fails); `null` is none.
pub fn finite_text(value: Option<&Value>) -> Option<f64> {
    let number = match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => {
            let cleaned = text.replace(',', "");
            crate::legacy_import::desk_projection::pyv::float_py(Some(&Value::String(cleaned)))
        }
        _ => None,
    }?;
    number.is_finite().then_some(number)
}

/// Python truthiness of an optional float (`x or y`, `if x`): `None` and `0.0` are false.
fn truthy(value: Option<f64>) -> bool {
    value.is_some_and(|number| number != 0.0)
}

/// `night_market._epoch_seconds_to_iso`: epoch seconds → ISO UTC; non-finite or ≤ 0 → none.
fn epoch_seconds_to_iso(value: Option<&Value>) -> Value {
    finite_text(value)
        .filter(|seconds| *seconds > 0.0)
        .and_then(from_timestamp)
        .and_then(isoformat_utc)
        .map_or(Value::Null, Value::String)
}

/// The `meta` of one chart answer (`(((payload.get("chart") or {}).get("result") or [{}])[0]
/// .get("meta")) or {}`); `Err` where Python's attribute access would raise.
fn chart_meta(payload: &Value) -> Result<Map<String, Value>, PublicHttpError> {
    let raise = |what: &str| PublicHttpError {
        kind: "AttributeError",
        detail: format!("chart answer: {what}"),
    };
    let Some(payload) = payload.as_object() else {
        // `yahoo_chart_payload` turns a non-dict body into `{}`.
        return Ok(Map::new());
    };
    let chart = match payload.get("chart") {
        None | Some(Value::Null) => return Ok(Map::new()),
        Some(Value::Object(chart)) => chart,
        Some(other) if !py_truthy(other) => return Ok(Map::new()),
        Some(_) => return Err(raise("chart is not a mapping")),
    };
    let first = match chart.get("result") {
        Some(Value::Array(items)) if !items.is_empty() => &items[0],
        Some(other) if py_truthy(other) => {
            return Err(raise("result is not a list"));
        }
        _ => return Ok(Map::new()),
    };
    let Value::Object(first) = first else {
        return Err(raise("result[0] is not a mapping"));
    };
    match first.get("meta") {
        Some(Value::Object(meta)) => Ok(meta.clone()),
        Some(other) if py_truthy(other) => Err(raise("meta is not a mapping")),
        _ => Ok(Map::new()),
    }
}

/// Python truthiness of a JSON value.
pub fn py_truthy(value: &Value) -> bool {
    crate::legacy_import::py::truthy(value)
}

/// `night_market.fetch_yahoo_quotes`: one row per symbol with a finite price (module doc).
///
/// # Errors
///
/// The first failed call (the Python loop raises out of the whole read).
pub async fn fetch_yahoo_quotes<H: PublicJson>(
    http: &H,
    symbols: &[(&str, &str)],
) -> Result<Vec<Value>, PublicHttpError> {
    let mut rows = Vec::new();
    for (symbol, label) in symbols {
        let url = format!("{YAHOO_CHART_URL}{symbol}");
        let payload = http
            .get_json(
                &url,
                &[("interval", "1m"), ("range", "1d")],
                YAHOO_QUOTE_TIMEOUT,
            )
            .await?;
        let meta = chart_meta(&payload)?;
        let Some(price) = finite_text(meta.get("regularMarketPrice")) else {
            continue;
        };
        let chart_prev = finite_text(meta.get("chartPreviousClose"));
        let prev = if truthy(chart_prev) {
            chart_prev
        } else {
            finite_text(meta.get("previousClose"))
        };
        let change = prev
            .filter(|prev| *prev != 0.0)
            .map(|prev| (price - prev) / prev * 100.0);
        rows.push(json!({
            "symbol": symbol,
            "label": label,
            "current": float_value(Some(price)),
            "prev_close": float_value(prev),
            "change_pct": float_value(change.map(|change| py_round(change, 2))),
            "market_time_utc": epoch_seconds_to_iso(meta.get("regularMarketTime")),
        }));
    }
    Ok(rows)
}

/// `live_axes._us_futures_live` in a one-shot run (no process cache): the futures rows, or the
/// honest blank when none was read.
pub async fn us_futures_live<H: PublicJson, A: QuoteApi>(ctx: &mut DeskContext<H, A>) -> Value {
    let rows = fetch_yahoo_quotes(&ctx.http, &US_FUTURES_SYMBOLS)
        .await
        .unwrap_or_default();
    if rows.is_empty() {
        return json!({
            "rows": [],
            "fetched_at_utc": null,
            "source": "yahoo",
            "blank_reason": "선물 시세 조회 실패(Yahoo 무응답) — 실시간 미국 신호 결손.",
        });
    }
    json!({
        "rows": rows,
        "fetched_at_utc": ctx.now_iso(),
        "source": "yahoo",
        "blank_reason": null,
    })
}

/// `live_axes._fx_blank`.
pub fn fx_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": "fx_live.v1",
        "status": status,
        "symbol": USDKRW_YAHOO_SYMBOL,
        "usdkrw": null,
        "prev_close": null,
        "change": null,
        "change_pct": null,
        "market_time_utc": null,
        "fetched_at_utc": null,
        "source": "yahoo:KRW=X",
        "blank_reason": reason,
    })
}

/// `live_axes._fx_live`: USD/KRW, its previous close and the change, or why not.
pub async fn fx_live<H: PublicJson, A: QuoteApi>(ctx: &mut DeskContext<H, A>) -> Value {
    let rows = match fetch_yahoo_quotes(&ctx.http, &[(USDKRW_YAHOO_SYMBOL, "USD/KRW")]).await {
        Ok(rows) => rows,
        Err(error) => {
            return fx_blank(
                &format!("USD/KRW 조회 실패({}).", error.kind()),
                "UNAVAILABLE",
            );
        }
    };
    let row = rows
        .iter()
        .find(|row| row.get("symbol").and_then(Value::as_str) == Some(USDKRW_YAHOO_SYMBOL));
    let rate = row.and_then(|row| finite_text(row.get("current")));
    let (Some(row), Some(rate)) = (row, rate.filter(|rate| *rate > 0.0)) else {
        return fx_blank("USD/KRW 값 없음 — 원천 응답에 현재가가 없음.", "EMPTY");
    };
    let prev = finite_text(row.get("prev_close")).filter(|prev| *prev > 0.0);
    let change = prev.map(|prev| py_round(rate - prev, 4));
    let change_pct = prev.map(|prev| py_round((rate - prev) / prev * 100.0, 2));
    json!({
        "schema": "fx_live.v1",
        "status": "OBSERVED",
        "symbol": USDKRW_YAHOO_SYMBOL,
        "usdkrw": float_value(Some(rate)),
        "prev_close": float_value(prev),
        "change": float_value(change),
        "change_pct": float_value(change_pct),
        "market_time_utc": row.get("market_time_utc").cloned().unwrap_or(Value::Null),
        "fetched_at_utc": ctx.now_iso(),
        "source": "yahoo:KRW=X",
        "blank_reason": if prev.is_some() {
            Value::Null
        } else {
            json!("전일 종가 없음 — 원천이 chartPreviousClose 를 싣지 않음(등락 미표기).")
        },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::testing::{FakeHttp, assert_json_eq, context};
    use super::*;

    fn http() -> FakeHttp {
        let mut http = FakeHttp::default();
        let chart = |meta: Value| Ok(json!({"chart": {"result": [{"meta": meta}]}}));
        http.answers.insert(
            format!("{YAHOO_CHART_URL}ES=F"),
            chart(
                json!({"regularMarketPrice": 6712.25, "chartPreviousClose": 6689.5,
                         "previousClose": 6690.0, "regularMarketTime": 1_760_400_000}),
            ),
        );
        // `chartPreviousClose` 0 is falsy: the previous close is `previousClose`.
        http.answers.insert(
            format!("{YAHOO_CHART_URL}NQ=F"),
            chart(
                json!({"regularMarketPrice": 24901.75, "chartPreviousClose": 0,
                         "previousClose": 24811.125, "regularMarketTime": 1_760_400_060}),
            ),
        );
        http.answers.insert(
            format!("{YAHOO_CHART_URL}KRW=X"),
            chart(
                json!({"regularMarketPrice": 1426.719970703125, "chartPreviousClose": 1421.5,
                         "regularMarketTime": 1_760_399_999}),
            ),
        );
        http
    }

    /// The Python axes' output on the same recorded charts (`night_market.fetch_yahoo_quotes`
    /// with `yahoo_chart_payload` answering them; `_fx_live`), `fetched_at_utc` the run's clock.
    #[tokio::test]
    async fn the_futures_and_fx_axes_read_the_charts_as_python_did() {
        let mut ctx = context(
            http(),
            Err("none".into()),
            "unused".into(),
            "2026-10-14T00:00:30+00:00",
        );
        let futures = us_futures_live(&mut ctx).await;
        assert_json_eq(
            &futures,
            &json!({
                "rows": [
                    {"symbol": "ES=F", "label": "S&P500 선물", "current": 6712.25,
                     "prev_close": 6689.5, "change_pct": 0.34,
                     "market_time_utc": "2025-10-14T00:00:00+00:00"},
                    {"symbol": "NQ=F", "label": "나스닥100 선물", "current": 24901.75,
                     "prev_close": 24811.125, "change_pct": 0.37,
                     "market_time_utc": "2025-10-14T00:01:00+00:00"}
                ],
                "fetched_at_utc": "2026-10-14T00:00:30+00:00",
                "source": "yahoo",
                "blank_reason": null
            }),
        );
        let fx = fx_live(&mut ctx).await;
        assert_json_eq(
            &fx,
            &json!({"schema": "fx_live.v1", "status": "OBSERVED", "symbol": "KRW=X",
                    "usdkrw": 1426.719970703125, "prev_close": 1421.5, "change": 5.22,
                    "change_pct": 0.37, "market_time_utc": "2025-10-13T23:59:59+00:00",
                    "fetched_at_utc": "2026-10-14T00:00:30+00:00",
                    "source": "yahoo:KRW=X", "blank_reason": null}),
        );
        // Without a previous close: the rate, no change, the reason.
        let mut bare = http();
        bare.answers.insert(
            format!("{YAHOO_CHART_URL}KRW=X"),
            Ok(
                json!({"chart": {"result": [{"meta": {"regularMarketPrice": 1426.7,
                                                      "regularMarketTime": 1_760_399_999}}]}}),
            ),
        );
        let mut ctx = context(
            bare,
            Err("none".into()),
            "unused".into(),
            "2026-10-14T00:00:30+00:00",
        );
        assert_json_eq(
            &fx_live(&mut ctx).await,
            &json!({"schema": "fx_live.v1", "status": "OBSERVED", "symbol": "KRW=X",
                    "usdkrw": 1426.7, "prev_close": null, "change": null, "change_pct": null,
                    "market_time_utc": "2025-10-13T23:59:59+00:00",
                    "fetched_at_utc": "2026-10-14T00:00:30+00:00", "source": "yahoo:KRW=X",
                    "blank_reason": "전일 종가 없음 — 원천이 chartPreviousClose 를 싣지 않음(등락 미표기)."}),
        );
    }

    /// A failed call: the futures blank, the FX blank naming the exception.
    #[tokio::test]
    async fn a_failed_call_is_the_honest_blank() {
        let mut down = FakeHttp::default();
        down.answers
            .insert(format!("{YAHOO_CHART_URL}KRW=X"), Err("ReadTimeout"));
        let mut ctx = context(
            down,
            Err("none".into()),
            "unused".into(),
            "2026-10-14T00:00:30+00:00",
        );
        assert_json_eq(
            &us_futures_live(&mut ctx).await,
            &json!({"rows": [], "fetched_at_utc": null, "source": "yahoo",
                    "blank_reason": "선물 시세 조회 실패(Yahoo 무응답) — 실시간 미국 신호 결손."}),
        );
        assert_json_eq(
            &fx_live(&mut ctx).await,
            &fx_blank("USD/KRW 조회 실패(ReadTimeout).", "UNAVAILABLE"),
        );
    }
}
