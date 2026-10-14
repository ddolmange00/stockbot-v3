//! The tokenized-market axis (`live_axes._tokenized_markets_live` over
//! `stockbot/analysis/tokenized_markets.py` `TokenizedMarketsProvider.snapshot`): Bybit's public
//! market API read as two product families that are never merged into one "tokenized stock"
//! type — backed spot tokens (xStocks, [`SOURCE_XSTOCK`]: a token, no shareholder rights) and
//! USDT-settled equity perpetuals ([`SOURCE_TRADFI_PERP`]: a derivative, no ownership).
//!
//! # One run
//!
//! One instant ([`DeskContext::now_iso`]) stamps the snapshot's `as_of` and every row's
//! `fetched_at_utc`. Each family, spot then linear, is read as Python reads it:
//! 1. `instruments-info?category=…&symbolType=…&limit=1000`, then `tickers?category=…` (a failed
//!    instruments call skips the tickers call);
//! 2. both bodies checked — the **tickers first**, then the instruments, so when both are bad
//!    the tickers' failure is the one recorded. A body is good when it is an object whose
//!    `str(retCode)` is `"0"` and whose `result.list` is a list; its object items are the rows;
//! 3. one row per instrument with a non-blank (stripped) symbol, joined to the ticker of that
//!    symbol (the tickers keyed by their unstripped symbol, the last one winning);
//! 4. a `result.nextPageCursor` left on either body is recorded in `truncated_pages`
//!    (`"{source_type}:instruments"`, `"{source_type}:tickers"`): only the first page was read.
//!
//! A family is all or nothing. Its failure is one `errors` entry —
//! `"{source_type}:RET_CODE_{str(retCode)}"` for a body error, else
//! `"{source_type}:{exception name}"` (the transport's `httpx` name, or `ValueError` for a body
//! of the wrong shape) — and the other family goes on. No row at all is `UNAVAILABLE` with the
//! blank reason; rows with an error or a truncation are `PARTIAL`; else `OBSERVED`.
//!
//! # Numbers
//!
//! Every price field is `_finite`: a JSON number or numeric text read by Python `float()`, kept
//! when finite, a `bool` refused — and a JSON float even when whole (`250.0`). The spot token's
//! underlying-equivalent price is `last / xstockMultiplier` (multiplier > 0); the 24 h change in
//! percent is `round(price24hPcnt × 100, 8)`. Both are finite for any real answer. On a hostile
//! one (a multiplier like `1e-300`, a ratio beyond ~1.8e306) they overflow to infinity: Python
//! carries the infinity into its payload, and its store then refuses the whole publish
//! (`allow_nan=False`). JSON cannot carry it and a bare `null` would hide it, so here that field
//! is `null` **and** the family records `"{source_type}:NON_FINITE_{field}:{symbol}"` in `errors`
//! (the snapshot is `PARTIAL`) — the run's other values are still published.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Map, Value, json};
use stock_stream::public_http::PublicHttpError;
use stock_stream::tape::QuoteApi;

use super::{DeskContext, PublicJson};
use crate::legacy_import::desk_projection::pyv::{float_value, number, str_or_empty};
use crate::legacy_import::py::{py_round, py_str_opt, py_strip};

/// `tokenized_markets.BYBIT_INSTRUMENTS_URL`.
pub const BYBIT_INSTRUMENTS_URL: &str = "https://api.bybit.com/v5/market/instruments-info";
/// `tokenized_markets.BYBIT_TICKERS_URL`.
pub const BYBIT_TICKERS_URL: &str = "https://api.bybit.com/v5/market/tickers";
/// `SOURCE_XSTOCK`: Bybit's backed spot equity tokens (xStocks).
pub const SOURCE_XSTOCK: &str = "BYBIT_XSTOCK_SPOT";
/// `SOURCE_TRADFI_PERP`: Bybit's USDT-settled equity perpetuals.
pub const SOURCE_TRADFI_PERP: &str = "BYBIT_TRADFI_PERP";
/// `TOKENIZED_MARKETS_SCHEMA`.
pub const TOKENIZED_MARKETS_SCHEMA: &str = "tokenized_markets.v1";
/// The Python read's `httpx.get(..., timeout=10.0)`.
pub const BYBIT_TIMEOUT: Duration = Duration::from_secs(10);

/// The snapshot's `source`.
const SOURCE: &str = "Bybit public market API";
/// The snapshot's `blank_reason` when no row was read.
const NO_ROWS_REASON: &str = "Bybit 공개 상품·시세 응답 없음.";
/// `snapshot`'s requests: `(category, symbolType, source_type)`, in order.
const FAMILIES: [(&str, &str, &str); 2] = [
    ("spot", "xstocks", SOURCE_XSTOCK),
    ("linear", "stock", SOURCE_TRADFI_PERP),
];
/// `_KOREAN_PERP_NAMES`: the symbols whose underlying is a KR listing, by their Korean name.
const KOREAN_PERP_NAMES: [(&str, &str); 5] = [
    ("HYUNDAIUSDT", "현대차"),
    ("SKHYNIXUSDT", "SK하이닉스"),
    ("SKHYUSDT", "SK하이닉스 ADR"),
    ("SAMSUNGUSDT", "삼성전자"),
    ("SAMSUNGEMUSDT", "삼성전자 우선주"),
];
/// A spot row's `disclaimer`.
const SPOT_DISCLAIMER: &str = "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음.";
/// A perpetual row's `disclaimer`.
const PERP_DISCLAIMER: &str = "USDT 결제 파생상품; 기초주식 소유권·의결권·배당권 없음.";

/// `live_axes._tokenized_markets_blank(reason, status=...)`: the axis' value without a
/// snapshot. A fresh run never reaches it from [`tokenized_markets_live`] (the snapshot fails
/// soft per family, module doc); the desk projection's placeholder for an axis not fetched is
/// this value.
pub fn tokenized_markets_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": TOKENIZED_MARKETS_SCHEMA,
        "status": status,
        "as_of": null,
        "source": SOURCE,
        "rows": [],
        "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0},
        "errors": [],
        "blank_reason": reason,
    })
}

/// `str(value or fallback)`: the text of a truthy value (never empty), else `fallback`.
fn str_or(value: Option<&Value>, fallback: &str) -> String {
    let text = str_or_empty(value);
    if text.is_empty() {
        fallback.to_owned()
    } else {
        text
    }
}

/// The Python exception name of a failed call (`type(exc).__name__`).
fn exception_name(error: PublicHttpError) -> String {
    error.kind().to_owned()
}

/// `_result_rows`: the object rows of a good body (module doc, step 2); `Err` = the `errors`
/// entry's suffix (`RET_CODE_…` for `BybitResponseError`, else `ValueError`).
fn result_rows(payload: &Value) -> Result<Vec<&Map<String, Value>>, String> {
    let Some(payload) = payload.as_object() else {
        return Err("ValueError".to_owned());
    };
    let ret_code = py_str_opt(payload.get("retCode"));
    if ret_code != "0" {
        return Err(format!("RET_CODE_{ret_code}"));
    }
    match payload
        .get("result")
        .and_then(Value::as_object)
        .and_then(|result| result.get("list"))
    {
        Some(Value::Array(rows)) => Ok(rows.iter().filter_map(Value::as_object).collect()),
        _ => Err("ValueError".to_owned()),
    }
}

/// `bybit_next_cursor(payload)` is not blank: the body says more pages follow.
fn has_next_cursor(payload: &Value) -> bool {
    payload
        .get("result")
        .and_then(Value::as_object)
        .is_some_and(|result| !py_strip(&str_or_empty(result.get("nextPageCursor"))).is_empty())
}

/// `parse_bybit_market`: the rows of one family (module doc, steps 2–3) and the `errors` entries
/// of the values that overflowed (module doc, "Numbers"); `Err` = the family's `errors` entry's
/// suffix.
fn parse_market(
    instruments: &Value,
    tickers: &Value,
    source_type: &str,
    fetched_at: &str,
) -> Result<(Vec<Value>, Vec<String>), String> {
    let tickers: HashMap<String, &Map<String, Value>> = result_rows(tickers)?
        .into_iter()
        .map(|row| (str_or_empty(row.get("symbol")), row))
        .collect();
    let is_spot = source_type == SOURCE_XSTOCK;
    let no_ticker = Map::new();
    let mut output = Vec::new();
    let mut overflowed = Vec::new();
    for instrument in result_rows(instruments)? {
        let symbol = py_strip(&str_or_empty(instrument.get("symbol"))).to_owned();
        if symbol.is_empty() {
            continue;
        }
        let ticker = tickers.get(&symbol).copied().unwrap_or(&no_ticker);
        let multiplier = number(instrument.get("xstockMultiplier"));
        let last = number(ticker.get("lastPrice"));
        let equivalent = match (last, multiplier) {
            (Some(last), Some(multiplier)) if is_spot && multiplier > 0.0 => {
                Some(last / multiplier)
            }
            _ => None,
        };
        let korean = KOREAN_PERP_NAMES
            .iter()
            .find(|(perp, _)| *perp == symbol)
            .map(|(_, name)| *name);
        let display_name = korean.map_or_else(
            || str_or(instrument.get("baseCoin"), &symbol),
            str::to_owned,
        );
        let change_pct = number(ticker.get("price24hPcnt")).map(|ratio| py_round(ratio * 100.0, 8));
        for (field, value) in [
            ("underlying_equivalent_price", equivalent),
            ("change_24h_pct", change_pct),
        ] {
            if value.is_some_and(|value| !value.is_finite()) {
                overflowed.push(format!("{source_type}:NON_FINITE_{field}:{symbol}"));
            }
        }
        output.push(json!({
            "source_type": source_type,
            "venue": "bybit",
            "symbol": symbol,
            "display_name": display_name,
            "base_coin": str_or_empty(instrument.get("baseCoin")),
            "quote_coin": str_or_empty(instrument.get("quoteCoin")),
            "status": str_or(instrument.get("status"), "UNKNOWN"),
            "product_kind": if is_spot { "BACKED_EQUITY_TOKEN_SPOT" } else { "EQUITY_PERPETUAL" },
            "shareholder_rights": false,
            "underlying_multiplier": float_value(multiplier),
            "last_price": float_value(last),
            "mark_price": float_value(number(ticker.get("markPrice"))),
            "index_price": float_value(number(ticker.get("indexPrice"))),
            "underlying_equivalent_price": float_value(equivalent),
            "change_24h_pct": float_value(change_pct),
            "turnover_24h": float_value(number(ticker.get("turnover24h"))),
            "underlying_market": if korean.is_some() { json!("KR") } else { Value::Null },
            "fetched_at_utc": fetched_at,
            "disclaimer": if is_spot { SPOT_DISCLAIMER } else { PERP_DISCLAIMER },
        }));
    }
    Ok((output, overflowed))
}

/// One family's read (module doc, steps 1–4): its rows, its truncated endpoints and its
/// overflowed values' `errors` entries, or the family's `errors` entry's suffix.
async fn read_family<H: PublicJson>(
    http: &H,
    (category, symbol_type, source_type): (&str, &str, &str),
    fetched_at: &str,
) -> Result<(Vec<Value>, Vec<String>, Vec<String>), String> {
    let instruments = http
        .get_json(
            BYBIT_INSTRUMENTS_URL,
            &[
                ("category", category),
                ("symbolType", symbol_type),
                ("limit", "1000"),
            ],
            BYBIT_TIMEOUT,
        )
        .await
        .map_err(exception_name)?;
    let tickers = http
        .get_json(BYBIT_TICKERS_URL, &[("category", category)], BYBIT_TIMEOUT)
        .await
        .map_err(exception_name)?;
    let (rows, overflowed) = parse_market(&instruments, &tickers, source_type, fetched_at)?;
    let truncated: Vec<String> = [("instruments", &instruments), ("tickers", &tickers)]
        .into_iter()
        .filter(|(_, payload)| has_next_cursor(payload))
        .map(|(endpoint, _)| format!("{source_type}:{endpoint}"))
        .collect();
    Ok((rows, truncated, overflowed))
}

/// `live_axes._tokenized_markets_live` in a fresh process: `TokenizedMarketsProvider()
/// .snapshot()` (module doc). The snapshot cannot fail as a whole (each family fails soft), so
/// Python's `토큰화 시장 조회 실패(…)` blank is never this value.
pub async fn tokenized_markets_live<H: PublicJson, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
) -> Value {
    let observed = ctx.now_iso();
    let mut rows: Vec<Value> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut truncated: Vec<String> = Vec::new();
    for family in FAMILIES {
        match read_family(&ctx.http, family, &observed).await {
            Ok((found, cut, overflowed)) => {
                rows.extend(found);
                truncated.extend(cut);
                errors.extend(overflowed);
            }
            Err(why) => errors.push(format!("{}:{why}", family.2)),
        }
    }
    let status = if rows.is_empty() {
        "UNAVAILABLE"
    } else if !errors.is_empty() || !truncated.is_empty() {
        "PARTIAL"
    } else {
        "OBSERVED"
    };
    let count = |source: &str| {
        rows.iter()
            .filter(|row| row.get("source_type").and_then(Value::as_str) == Some(source))
            .count()
    };
    let counts = json!({
        "BYBIT_XSTOCK_SPOT": count(SOURCE_XSTOCK),
        "BYBIT_TRADFI_PERP": count(SOURCE_TRADFI_PERP),
    });
    let blank_reason = if rows.is_empty() {
        Value::from(NO_ROWS_REASON)
    } else {
        Value::Null
    };
    json!({
        "schema": TOKENIZED_MARKETS_SCHEMA,
        "status": status,
        "as_of": observed,
        "source": SOURCE,
        "rows": Value::Array(rows),
        "counts": counts,
        "errors": errors,
        "truncated_pages": truncated,
        "blank_reason": blank_reason,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::super::clock::parse_iso;
    use super::super::testing::{FakeHttp, ScriptedKis, assert_json_eq, context};
    use super::*;

    /// Recorded Bybit answers by `(url, category)`: the two families share both URLs and differ
    /// only in the `category` query, which [`FakeHttp`] ignores. An unrecorded call is a
    /// `ConnectError`, as there (the harness' `fetch` answers the same way).
    struct BybitHttp {
        answers: BTreeMap<(String, String), Result<Value, &'static str>>,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl BybitHttp {
        fn with(answers: Vec<(&str, &str, Result<Value, &'static str>)>) -> BybitHttp {
            BybitHttp {
                answers: answers
                    .into_iter()
                    .map(|(url, category, answer)| ((url.to_owned(), category.to_owned()), answer))
                    .collect(),
                calls: Arc::default(),
            }
        }
    }

    impl PublicJson for BybitHttp {
        fn get_json(
            &self,
            url: &str,
            params: &[(&str, &str)],
            _timeout: Duration,
        ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
            let query: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
            if let Ok(mut calls) = self.calls.lock() {
                calls.push(format!("GET {url}?{}", query.join("&")));
            }
            let category = params
                .iter()
                .find(|(key, _)| *key == "category")
                .map_or("", |(_, value)| *value);
            let answer = match self.answers.get(&(url.to_owned(), category.to_owned())) {
                Some(Ok(body)) => Ok(body.clone()),
                Some(&Err(kind)) => Err(PublicHttpError {
                    kind,
                    detail: format!("{url} {category}"),
                }),
                None => Err(PublicHttpError {
                    kind: "ConnectError",
                    detail: format!("no recorded answer for {url} {category}"),
                }),
            };
            async move { answer }
        }

        fn post_json(
            &self,
            url: &str,
            _body: &Value,
            _timeout: Duration,
        ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
            let answer = Err(PublicHttpError {
                kind: "ConnectError",
                detail: format!("no POST expected to {url}"),
            });
            async move { answer }
        }

        fn get_text(
            &self,
            url: &str,
            _params: &[(&str, &str)],
            _timeout: Duration,
        ) -> impl std::future::Future<Output = Result<String, PublicHttpError>> + Send {
            let answer = Err(PublicHttpError {
                kind: "ConnectError",
                detail: format!("no text call expected to {url}"),
            });
            async move { answer }
        }

        fn get_json_keyed(
            &self,
            url: &str,
            _params: &[(&str, &str)],
            _headers: &[(&str, &str)],
            _timeout: Duration,
        ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
            let answer = Err(PublicHttpError {
                kind: "ConnectError",
                detail: format!("no keyed call expected to {url}"),
            });
            async move { answer }
        }

        fn get_bytes_keyed(
            &self,
            url: &str,
            _params: &[(&str, &str)],
            _timeout: Duration,
        ) -> impl std::future::Future<Output = Result<Vec<u8>, PublicHttpError>> + Send {
            let answer = Err(PublicHttpError {
                kind: "ConnectError",
                detail: format!("no binary call expected to {url}"),
            });
            async move { answer }
        }
    }

    fn bybit_context(http: BybitHttp, now: &str) -> DeskContext<BybitHttp, ScriptedKis> {
        let at = parse_iso(now).expect("a fixed instant");
        DeskContext::new(
            http,
            Err("none".into()),
            (PathBuf::from("unused"), PathBuf::from("unused")),
            None,
            Arc::new(move || at),
        )
    }

    fn calls(http: &BybitHttp) -> Vec<String> {
        http.calls
            .lock()
            .map(|calls| calls.clone())
            .unwrap_or_default()
    }

    /// `test_tokenized_markets._payload`.
    fn payload(rows: Value) -> Value {
        json!({"retCode": 0, "result": {"list": rows}})
    }

    const SPOT_INSTRUMENTS: &str = "GET https://api.bybit.com/v5/market/instruments-info?category=spot&symbolType=xstocks&limit=1000";
    const SPOT_TICKERS: &str = "GET https://api.bybit.com/v5/market/tickers?category=spot";
    const PERP_INSTRUMENTS: &str = "GET https://api.bybit.com/v5/market/instruments-info?category=linear&symbolType=stock&limit=1000";
    const PERP_TICKERS: &str = "GET https://api.bybit.com/v5/market/tickers?category=linear";

    /// The Python unit tests' xStock (`test_xstock_multiplier_normalizes_underlying_…`) and perp
    /// (`test_tradfi_perp_is_kept_separate_and_korean_labeled`) bodies as one snapshot: both
    /// families observed, the multiplier-normalized spot price, the Korean label and `KR`
    /// market of the perp, floats where Python has floats, the run's instant (with
    /// microseconds) on `as_of` and every row; the four calls in Python's order.
    #[tokio::test]
    async fn the_two_families_read_as_python_read_them() {
        let http = BybitHttp::with(vec![
            (
                BYBIT_INSTRUMENTS_URL,
                "spot",
                Ok(payload(json!([
                    {"symbol": "AAPLXUSDT", "baseCoin": "AAPLX", "quoteCoin": "USDT",
                     "status": "Trading", "xstockMultiplier": "0.1"}
                ]))),
            ),
            (
                BYBIT_TICKERS_URL,
                "spot",
                Ok(payload(json!([
                    {"symbol": "AAPLXUSDT", "lastPrice": "25", "price24hPcnt": "0.0312",
                     "turnover24h": "123456.7"}
                ]))),
            ),
            (
                BYBIT_INSTRUMENTS_URL,
                "linear",
                Ok(payload(json!([
                    {"symbol": "SAMSUNGUSDT", "baseCoin": "SAMSUNG", "quoteCoin": "USDT",
                     "status": "Trading"}
                ]))),
            ),
            (
                BYBIT_TICKERS_URL,
                "linear",
                Ok(payload(json!([
                    {"symbol": "SAMSUNGUSDT", "lastPrice": "50", "markPrice": "50.1",
                     "indexPrice": "49.9", "price24hPcnt": "-0.0125"}
                ]))),
            ),
        ]);
        let mut ctx = bybit_context(http, "2026-10-14T01:02:03.456789+00:00");
        let snapshot = tokenized_markets_live(&mut ctx).await;
        assert_json_eq(
            &snapshot,
            &json!({"schema": "tokenized_markets.v1", "status": "OBSERVED",
                "as_of": "2026-10-14T01:02:03.456789+00:00", "source": "Bybit public market API",
                "rows": [
                    {"source_type": "BYBIT_XSTOCK_SPOT", "venue": "bybit", "symbol": "AAPLXUSDT",
                     "display_name": "AAPLX", "base_coin": "AAPLX", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "BACKED_EQUITY_TOKEN_SPOT",
                     "shareholder_rights": false, "underlying_multiplier": 0.1,
                     "last_price": 25.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": 250.0, "change_24h_pct": 3.12,
                     "turnover_24h": 123456.7, "underlying_market": null,
                     "fetched_at_utc": "2026-10-14T01:02:03.456789+00:00",
                     "disclaimer": "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음."},
                    {"source_type": "BYBIT_TRADFI_PERP", "venue": "bybit", "symbol": "SAMSUNGUSDT",
                     "display_name": "삼성전자", "base_coin": "SAMSUNG", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "EQUITY_PERPETUAL",
                     "shareholder_rights": false, "underlying_multiplier": null,
                     "last_price": 50.0, "mark_price": 50.1, "index_price": 49.9,
                     "underlying_equivalent_price": null, "change_24h_pct": -1.25,
                     "turnover_24h": null, "underlying_market": "KR",
                     "fetched_at_utc": "2026-10-14T01:02:03.456789+00:00",
                     "disclaimer": "USDT 결제 파생상품; 기초주식 소유권·의결권·배당권 없음."}
                ],
                "counts": {"BYBIT_XSTOCK_SPOT": 1, "BYBIT_TRADFI_PERP": 1}, "errors": [],
                "truncated_pages": [], "blank_reason": null}),
        );
        assert_eq!(
            calls(&ctx.http),
            [
                SPOT_INSTRUMENTS,
                SPOT_TICKERS,
                PERP_INSTRUMENTS,
                PERP_TICKERS
            ]
        );
    }

    /// `test_provider_keeps_one_product_family_when_other_fails`: the linear family raises
    /// (`RuntimeError`), the spot family stays, the snapshot is `PARTIAL` (a family gone is not a
    /// full observation); the failed instruments call skips the linear tickers call.
    #[tokio::test]
    async fn one_family_failing_keeps_the_other() {
        let http = BybitHttp::with(vec![
            (
                BYBIT_INSTRUMENTS_URL,
                "spot",
                Ok(payload(json!([
                    {"symbol": "AAPLXUSDT", "baseCoin": "AAPLX", "quoteCoin": "USDT",
                     "status": "Trading", "xstockMultiplier": "1"}
                ]))),
            ),
            (
                BYBIT_TICKERS_URL,
                "spot",
                Ok(payload(
                    json!([{"symbol": "AAPLXUSDT", "lastPrice": "250"}]),
                )),
            ),
            (BYBIT_INSTRUMENTS_URL, "linear", Err("RuntimeError")),
            (BYBIT_TICKERS_URL, "linear", Err("RuntimeError")),
        ]);
        let mut ctx = bybit_context(http, "2026-10-14T00:00:30+00:00");
        assert_json_eq(
            &tokenized_markets_live(&mut ctx).await,
            &json!({"schema": "tokenized_markets.v1", "status": "PARTIAL",
                "as_of": "2026-10-14T00:00:30+00:00", "source": "Bybit public market API",
                "rows": [
                    {"source_type": "BYBIT_XSTOCK_SPOT", "venue": "bybit", "symbol": "AAPLXUSDT",
                     "display_name": "AAPLX", "base_coin": "AAPLX", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "BACKED_EQUITY_TOKEN_SPOT",
                     "shareholder_rights": false, "underlying_multiplier": 1.0,
                     "last_price": 250.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": 250.0, "change_24h_pct": null,
                     "turnover_24h": null, "underlying_market": null,
                     "fetched_at_utc": "2026-10-14T00:00:30+00:00",
                     "disclaimer": "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음."}
                ],
                "counts": {"BYBIT_XSTOCK_SPOT": 1, "BYBIT_TRADFI_PERP": 0},
                "errors": ["BYBIT_TRADFI_PERP:RuntimeError"], "truncated_pages": [],
                "blank_reason": null}),
        );
        assert_eq!(
            calls(&ctx.http),
            [SPOT_INSTRUMENTS, SPOT_TICKERS, PERP_INSTRUMENTS]
        );
    }

    /// `test_body_level_error_is_recorded_instead_of_silently_empty_family`: a `retCode` 10001
    /// body is the `RET_CODE_10001` error, not an empty family; the other family's row stays and
    /// the blank reason is `null`.
    #[tokio::test]
    async fn a_body_level_error_is_recorded_not_an_empty_family() {
        let refused = json!({"retCode": 10001, "retMsg": "params error", "result": {}});
        let http = BybitHttp::with(vec![
            (BYBIT_INSTRUMENTS_URL, "spot", Ok(refused.clone())),
            (BYBIT_TICKERS_URL, "spot", Ok(refused)),
            (
                BYBIT_INSTRUMENTS_URL,
                "linear",
                Ok(payload(json!([
                    {"symbol": "SAMSUNGUSDT", "baseCoin": "SAMSUNG", "quoteCoin": "USDT",
                     "status": "Trading"}
                ]))),
            ),
            (
                BYBIT_TICKERS_URL,
                "linear",
                Ok(payload(
                    json!([{"symbol": "SAMSUNGUSDT", "lastPrice": "50"}]),
                )),
            ),
        ]);
        let mut ctx = bybit_context(http, "2026-10-14T00:00:30+00:00");
        assert_json_eq(
            &tokenized_markets_live(&mut ctx).await,
            &json!({"schema": "tokenized_markets.v1", "status": "PARTIAL",
                "as_of": "2026-10-14T00:00:30+00:00", "source": "Bybit public market API",
                "rows": [
                    {"source_type": "BYBIT_TRADFI_PERP", "venue": "bybit", "symbol": "SAMSUNGUSDT",
                     "display_name": "삼성전자", "base_coin": "SAMSUNG", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "EQUITY_PERPETUAL",
                     "shareholder_rights": false, "underlying_multiplier": null,
                     "last_price": 50.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": null, "change_24h_pct": null,
                     "turnover_24h": null, "underlying_market": "KR",
                     "fetched_at_utc": "2026-10-14T00:00:30+00:00",
                     "disclaimer": "USDT 결제 파생상품; 기초주식 소유권·의결권·배당권 없음."}
                ],
                "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 1},
                "errors": ["BYBIT_XSTOCK_SPOT:RET_CODE_10001"], "truncated_pages": [],
                "blank_reason": null}),
        );
    }

    /// `test_page_truncation_is_visible_in_the_receipt`: a `nextPageCursor` on the spot
    /// instruments is the `BYBIT_XSTOCK_SPOT:instruments` receipt and `PARTIAL` (a first page
    /// is not the whole list), with no error.
    #[tokio::test]
    async fn a_next_page_cursor_is_a_truncation_receipt() {
        let instrument = json!([
            {"symbol": "AAPLXUSDT", "baseCoin": "AAPLX", "quoteCoin": "USDT", "status": "Trading",
             "xstockMultiplier": "1"}
        ]);
        let mut first_page = payload(instrument.clone());
        first_page["result"]["nextPageCursor"] = json!("page-2");
        let ticker = payload(json!([{"symbol": "AAPLXUSDT", "lastPrice": "250"}]));
        let http = BybitHttp::with(vec![
            (BYBIT_INSTRUMENTS_URL, "spot", Ok(first_page)),
            (BYBIT_TICKERS_URL, "spot", Ok(ticker.clone())),
            (BYBIT_INSTRUMENTS_URL, "linear", Ok(payload(instrument))),
            (BYBIT_TICKERS_URL, "linear", Ok(ticker)),
        ]);
        let mut ctx = bybit_context(http, "2026-10-14T00:00:30+00:00");
        assert_json_eq(
            &tokenized_markets_live(&mut ctx).await,
            &json!({"schema": "tokenized_markets.v1", "status": "PARTIAL",
                "as_of": "2026-10-14T00:00:30+00:00", "source": "Bybit public market API",
                "rows": [
                    {"source_type": "BYBIT_XSTOCK_SPOT", "venue": "bybit", "symbol": "AAPLXUSDT",
                     "display_name": "AAPLX", "base_coin": "AAPLX", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "BACKED_EQUITY_TOKEN_SPOT",
                     "shareholder_rights": false, "underlying_multiplier": 1.0,
                     "last_price": 250.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": 250.0, "change_24h_pct": null,
                     "turnover_24h": null, "underlying_market": null,
                     "fetched_at_utc": "2026-10-14T00:00:30+00:00",
                     "disclaimer": "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음."},
                    {"source_type": "BYBIT_TRADFI_PERP", "venue": "bybit", "symbol": "AAPLXUSDT",
                     "display_name": "AAPLX", "base_coin": "AAPLX", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "EQUITY_PERPETUAL",
                     "shareholder_rights": false, "underlying_multiplier": 1.0,
                     "last_price": 250.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": null, "change_24h_pct": null,
                     "turnover_24h": null, "underlying_market": null,
                     "fetched_at_utc": "2026-10-14T00:00:30+00:00",
                     "disclaimer": "USDT 결제 파생상품; 기초주식 소유권·의결권·배당권 없음."}
                ],
                "counts": {"BYBIT_XSTOCK_SPOT": 1, "BYBIT_TRADFI_PERP": 1}, "errors": [],
                "truncated_pages": ["BYBIT_XSTOCK_SPOT:instruments"], "blank_reason": null}),
        );
    }

    /// A value that overflows (a hostile multiplier: `1e10 / 1e-300`) is `null` and named in
    /// `errors` (`PARTIAL`) — never a bare `null` (module doc, "Numbers"; Python refused the
    /// whole publish here, so there is no harness output to compare).
    #[tokio::test]
    async fn an_overflowed_value_is_null_and_named_in_errors() {
        let spot = payload(json!([
            {"symbol": "AAPLXUSDT", "baseCoin": "AAPLX", "quoteCoin": "USDT", "status": "Trading",
             "xstockMultiplier": "1e-300"}
        ]));
        let ticker = payload(json!([{"symbol": "AAPLXUSDT", "lastPrice": "1e10"}]));
        let http = BybitHttp::with(vec![
            (BYBIT_INSTRUMENTS_URL, "spot", Ok(spot)),
            (BYBIT_TICKERS_URL, "spot", Ok(ticker)),
            (BYBIT_INSTRUMENTS_URL, "linear", Ok(payload(json!([])))),
            (BYBIT_TICKERS_URL, "linear", Ok(payload(json!([])))),
        ]);
        let mut ctx = bybit_context(http, "2026-10-14T00:00:30+00:00");
        let snapshot = tokenized_markets_live(&mut ctx).await;
        assert_eq!(snapshot["status"], "PARTIAL");
        assert_eq!(
            snapshot["rows"][0]["underlying_equivalent_price"],
            Value::Null
        );
        assert_eq!(
            snapshot["errors"],
            json!(["BYBIT_XSTOCK_SPOT:NON_FINITE_underlying_equivalent_price:AAPLXUSDT"])
        );
    }

    /// Failed requests: the exception name lands in `errors` per family (the snapshot's own
    /// fail-soft), never in a `조회 실패` blank; no row is `UNAVAILABLE` with the fixed reason.
    /// A timed-out instruments call skips its tickers call; a tickers body that is not JSON is
    /// `JSONDecodeError`. The same through the shared `FakeHttp` (both instruments calls time
    /// out).
    #[tokio::test]
    async fn failed_requests_name_the_exception_in_errors() {
        let http = BybitHttp::with(vec![
            (BYBIT_INSTRUMENTS_URL, "spot", Err("ReadTimeout")),
            (
                BYBIT_INSTRUMENTS_URL,
                "linear",
                Ok(payload(json!([
                    {"symbol": "SAMSUNGUSDT", "baseCoin": "SAMSUNG", "quoteCoin": "USDT",
                     "status": "Trading"}
                ]))),
            ),
            (BYBIT_TICKERS_URL, "linear", Err("JSONDecodeError")),
        ]);
        let mut ctx = bybit_context(http, "2026-10-14T00:00:30+00:00");
        assert_json_eq(
            &tokenized_markets_live(&mut ctx).await,
            &json!({"schema": "tokenized_markets.v1", "status": "UNAVAILABLE",
                "as_of": "2026-10-14T00:00:30+00:00", "source": "Bybit public market API",
                "rows": [], "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0},
                "errors": ["BYBIT_XSTOCK_SPOT:ReadTimeout", "BYBIT_TRADFI_PERP:JSONDecodeError"],
                "truncated_pages": [], "blank_reason": "Bybit 공개 상품·시세 응답 없음."}),
        );
        assert_eq!(
            calls(&ctx.http),
            [SPOT_INSTRUMENTS, PERP_INSTRUMENTS, PERP_TICKERS]
        );

        let mut down = FakeHttp::default();
        down.answers
            .insert(BYBIT_INSTRUMENTS_URL.to_owned(), Err("ReadTimeout"));
        let mut ctx = context(
            down,
            Err("none".into()),
            "unused".into(),
            "2026-10-14T00:00:30+00:00",
        );
        assert_json_eq(
            &tokenized_markets_live(&mut ctx).await,
            &json!({"schema": "tokenized_markets.v1", "status": "UNAVAILABLE",
                "as_of": "2026-10-14T00:00:30+00:00", "source": "Bybit public market API",
                "rows": [], "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0},
                "errors": ["BYBIT_XSTOCK_SPOT:ReadTimeout", "BYBIT_TRADFI_PERP:ReadTimeout"],
                "truncated_pages": [], "blank_reason": "Bybit 공개 상품·시세 응답 없음."}),
        );
        let made = ctx.http.calls.lock().map(|c| c.clone()).unwrap_or_default();
        assert_eq!(made, [SPOT_INSTRUMENTS, PERP_INSTRUMENTS]);
    }

    /// Python's value rules on odd but well-formed bodies: a stripped instrument symbol joined
    /// to the last ticker of that unstripped symbol; non-object and blank-symbol rows skipped;
    /// a falsy `status` `UNKNOWN`, a missing `baseCoin` the symbol, a `null` coin `""`; a
    /// multiplier of 0 kept (`0.0`) but no equivalent price; `bool` and `inf`/`nan` text
    /// refused; numeric text with spaces and `_`, integer prices as floats; rounding to 8
    /// places; a Korean-named symbol labelled even in the spot family; a perp multiplier shown
    /// but never dividing; `retCode` text `"0"` accepted; a blank cursor is no truncation.
    #[tokio::test]
    async fn python_value_rules_on_odd_rows() {
        let http = BybitHttp::with(vec![
            (
                BYBIT_INSTRUMENTS_URL,
                "spot",
                Ok(payload(json!([
                    {"symbol": " AAPLXUSDT ", "quoteCoin": null, "xstockMultiplier": 0},
                    "junk",
                    {"symbol": "", "baseCoin": "EMPTY"},
                    {"symbol": "TSLAXUSDT", "baseCoin": "TSLAX", "quoteCoin": "USDT", "status": 0,
                     "xstockMultiplier": true},
                    {"symbol": "NVDAXUSDT", "baseCoin": "NVDAX", "quoteCoin": "USDT",
                     "status": "Trading", "xstockMultiplier": " 0.5 "},
                    {"symbol": "SAMSUNGUSDT", "baseCoin": "SAMX", "quoteCoin": "USDT",
                     "status": "Trading", "xstockMultiplier": 4}
                ]))),
            ),
            (
                BYBIT_TICKERS_URL,
                "spot",
                Ok(payload(json!([
                    {"symbol": " AAPLXUSDT ", "lastPrice": "999"},
                    {"symbol": "AAPLXUSDT", "lastPrice": "1"},
                    {"symbol": "AAPLXUSDT", "lastPrice": " 1_000.5 ", "price24hPcnt": "inf",
                     "markPrice": 12, "indexPrice": true, "turnover24h": "nan"},
                    {"symbol": "TSLAXUSDT", "lastPrice": "300", "price24hPcnt": "0.012345678912"},
                    {"symbol": "NVDAXUSDT", "lastPrice": 90, "price24hPcnt": 0,
                     "turnover24h": "1e3"},
                    {"symbol": "SAMSUNGUSDT", "lastPrice": "100"},
                    7
                ]))),
            ),
            (
                BYBIT_INSTRUMENTS_URL,
                "linear",
                Ok(json!({"retCode": "0", "result": {"list": [
                    {"symbol": "SKHYUSDT", "baseCoin": "SKHY", "quoteCoin": "USDT",
                     "status": "Trading"},
                    {"symbol": "NVDAUSDT", "baseCoin": "NVDA", "quoteCoin": "USDT",
                     "status": "PreLaunch", "xstockMultiplier": "2"}
                ], "nextPageCursor": "   "}})),
            ),
            (
                BYBIT_TICKERS_URL,
                "linear",
                Ok(json!({"retCode": 0, "result": {"list": [
                    {"symbol": "SKHYUSDT", "lastPrice": "61.5", "markPrice": "61.4",
                     "indexPrice": "61.45", "price24hPcnt": "-0.0125", "turnover24h": "98765"},
                    {"symbol": "NVDAUSDT", "lastPrice": "180", "price24hPcnt": "0.5"}
                ], "nextPageCursor": null}})),
            ),
        ]);
        let mut ctx = bybit_context(http, "2026-10-14T00:00:30.000001+00:00");
        assert_json_eq(
            &tokenized_markets_live(&mut ctx).await,
            &json!({"schema": "tokenized_markets.v1", "status": "OBSERVED",
                "as_of": "2026-10-14T00:00:30.000001+00:00", "source": "Bybit public market API",
                "rows": [
                    {"source_type": "BYBIT_XSTOCK_SPOT", "venue": "bybit", "symbol": "AAPLXUSDT",
                     "display_name": "AAPLXUSDT", "base_coin": "", "quote_coin": "",
                     "status": "UNKNOWN", "product_kind": "BACKED_EQUITY_TOKEN_SPOT",
                     "shareholder_rights": false, "underlying_multiplier": 0.0,
                     "last_price": 1000.5, "mark_price": 12.0, "index_price": null,
                     "underlying_equivalent_price": null, "change_24h_pct": null,
                     "turnover_24h": null, "underlying_market": null,
                     "fetched_at_utc": "2026-10-14T00:00:30.000001+00:00",
                     "disclaimer": "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음."},
                    {"source_type": "BYBIT_XSTOCK_SPOT", "venue": "bybit", "symbol": "TSLAXUSDT",
                     "display_name": "TSLAX", "base_coin": "TSLAX", "quote_coin": "USDT",
                     "status": "UNKNOWN", "product_kind": "BACKED_EQUITY_TOKEN_SPOT",
                     "shareholder_rights": false, "underlying_multiplier": null,
                     "last_price": 300.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": null, "change_24h_pct": 1.23456789,
                     "turnover_24h": null, "underlying_market": null,
                     "fetched_at_utc": "2026-10-14T00:00:30.000001+00:00",
                     "disclaimer": "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음."},
                    {"source_type": "BYBIT_XSTOCK_SPOT", "venue": "bybit", "symbol": "NVDAXUSDT",
                     "display_name": "NVDAX", "base_coin": "NVDAX", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "BACKED_EQUITY_TOKEN_SPOT",
                     "shareholder_rights": false, "underlying_multiplier": 0.5,
                     "last_price": 90.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": 180.0, "change_24h_pct": 0.0,
                     "turnover_24h": 1000.0, "underlying_market": null,
                     "fetched_at_utc": "2026-10-14T00:00:30.000001+00:00",
                     "disclaimer": "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음."},
                    {"source_type": "BYBIT_XSTOCK_SPOT", "venue": "bybit", "symbol": "SAMSUNGUSDT",
                     "display_name": "삼성전자", "base_coin": "SAMX", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "BACKED_EQUITY_TOKEN_SPOT",
                     "shareholder_rights": false, "underlying_multiplier": 4.0,
                     "last_price": 100.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": 25.0, "change_24h_pct": null,
                     "turnover_24h": null, "underlying_market": "KR",
                     "fetched_at_utc": "2026-10-14T00:00:30.000001+00:00",
                     "disclaimer": "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음."},
                    {"source_type": "BYBIT_TRADFI_PERP", "venue": "bybit", "symbol": "SKHYUSDT",
                     "display_name": "SK하이닉스 ADR", "base_coin": "SKHY", "quote_coin": "USDT",
                     "status": "Trading", "product_kind": "EQUITY_PERPETUAL",
                     "shareholder_rights": false, "underlying_multiplier": null,
                     "last_price": 61.5, "mark_price": 61.4, "index_price": 61.45,
                     "underlying_equivalent_price": null, "change_24h_pct": -1.25,
                     "turnover_24h": 98765.0, "underlying_market": "KR",
                     "fetched_at_utc": "2026-10-14T00:00:30.000001+00:00",
                     "disclaimer": "USDT 결제 파생상품; 기초주식 소유권·의결권·배당권 없음."},
                    {"source_type": "BYBIT_TRADFI_PERP", "venue": "bybit", "symbol": "NVDAUSDT",
                     "display_name": "NVDA", "base_coin": "NVDA", "quote_coin": "USDT",
                     "status": "PreLaunch", "product_kind": "EQUITY_PERPETUAL",
                     "shareholder_rights": false, "underlying_multiplier": 2.0,
                     "last_price": 180.0, "mark_price": null, "index_price": null,
                     "underlying_equivalent_price": null, "change_24h_pct": 50.0,
                     "turnover_24h": null, "underlying_market": null,
                     "fetched_at_utc": "2026-10-14T00:00:30.000001+00:00",
                     "disclaimer": "USDT 결제 파생상품; 기초주식 소유권·의결권·배당권 없음."}
                ],
                "counts": {"BYBIT_XSTOCK_SPOT": 4, "BYBIT_TRADFI_PERP": 2}, "errors": [],
                "truncated_pages": [], "blank_reason": null}),
        );
    }

    /// Bodies of the wrong shape: the tickers are checked before the instruments (a missing
    /// `retCode` is `RET_CODE_None` even beside a bad instruments body), a non-object body or a
    /// `result.list` / `result` that is not a list / object is `ValueError`, a float `retCode`
    /// is `RET_CODE_0.0`; and two empty lists are no rows and no error.
    #[tokio::test]
    async fn malformed_bodies_are_errors_tickers_first() {
        let cases = [
            (
                vec![
                    (
                        BYBIT_INSTRUMENTS_URL,
                        "spot",
                        Ok(json!({"retCode": 0, "result": {}})),
                    ),
                    (
                        BYBIT_TICKERS_URL,
                        "spot",
                        Ok(json!({"result": {"list": []}})),
                    ),
                    (BYBIT_INSTRUMENTS_URL, "linear", Ok(json!([]))),
                    (BYBIT_TICKERS_URL, "linear", Ok(payload(json!([])))),
                ],
                json!([
                    "BYBIT_XSTOCK_SPOT:RET_CODE_None",
                    "BYBIT_TRADFI_PERP:ValueError"
                ]),
            ),
            (
                vec![
                    (
                        BYBIT_INSTRUMENTS_URL,
                        "spot",
                        Ok(json!({"retCode": 0.0, "result": {"list": []}})),
                    ),
                    (BYBIT_TICKERS_URL, "spot", Ok(payload(json!([])))),
                    (
                        BYBIT_INSTRUMENTS_URL,
                        "linear",
                        Ok(json!({"retCode": 0, "result": {"list": {"symbol": "X"}}})),
                    ),
                    (
                        BYBIT_TICKERS_URL,
                        "linear",
                        Ok(json!({"retCode": 0, "result": []})),
                    ),
                ],
                json!([
                    "BYBIT_XSTOCK_SPOT:RET_CODE_0.0",
                    "BYBIT_TRADFI_PERP:ValueError"
                ]),
            ),
            (
                vec![
                    (BYBIT_INSTRUMENTS_URL, "spot", Ok(payload(json!([])))),
                    (BYBIT_TICKERS_URL, "spot", Ok(payload(json!([])))),
                    (BYBIT_INSTRUMENTS_URL, "linear", Ok(payload(json!([])))),
                    (BYBIT_TICKERS_URL, "linear", Ok(payload(json!([])))),
                ],
                json!([]),
            ),
        ];
        for (answers, errors) in cases {
            let mut ctx = bybit_context(BybitHttp::with(answers), "2026-10-14T00:00:30+00:00");
            assert_json_eq(
                &tokenized_markets_live(&mut ctx).await,
                &json!({"schema": "tokenized_markets.v1", "status": "UNAVAILABLE",
                    "as_of": "2026-10-14T00:00:30+00:00", "source": "Bybit public market API",
                    "rows": [], "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0},
                    "errors": errors, "truncated_pages": [],
                    "blank_reason": "Bybit 공개 상품·시세 응답 없음."}),
            );
        }
    }

    /// `_tokenized_markets_blank` as Python prints it: the `조회 실패` reason `_tokenized_markets_live`
    /// gives a snapshot that is not a dict (`TypeError`), and a named status.
    #[test]
    fn the_blank_is_the_python_blank() {
        assert_json_eq(
            &tokenized_markets_blank("토큰화 시장 조회 실패(TypeError).", "UNAVAILABLE"),
            &json!({"schema": "tokenized_markets.v1", "status": "UNAVAILABLE", "as_of": null,
                "source": "Bybit public market API", "rows": [],
                "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0}, "errors": [],
                "blank_reason": "토큰화 시장 조회 실패(TypeError)."}),
        );
        assert_json_eq(
            &tokenized_markets_blank("reason", "NOT_REQUESTED"),
            &json!({"schema": "tokenized_markets.v1", "status": "NOT_REQUESTED", "as_of": null,
                "source": "Bybit public market API", "rows": [],
                "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0}, "errors": [],
                "blank_reason": "reason"}),
        );
    }
}
