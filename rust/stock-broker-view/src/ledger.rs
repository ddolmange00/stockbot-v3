//! The keyless follow-up of a committed sync — the port of
//! `stockbot/portfolio/toss_account_ledger.py` as
//! `scripts/ops/toss_snapshot_consumer.py` called it:
//!
//! 1. `apply_position_events` — a `NEW` position opens its frozen entry review
//!    and queues an analysis job; an `INCREASED` one counts a scale-in;
//! 2. `write_daily_pnl_sample` — today's `toss_pnl_sample.v1` (each market's
//!    own NAV in its own currency);
//! 3. STR-1 capital — today's `capital_snapshot.v1` (USD/KRW read only when USD
//!    cash is not zero) and, against the previous day's, at most one
//!    `capital_flow.v1` deposit/withdrawal (append-only revisions);
//! 4. `freeze_pending_buy_scores` — the first available SWING research score is
//!    frozen into each review, the current one refreshed.
//!
//! The consumer's fifth step, the legacy desk surface rebuild
//! (`refresh_stock_desk.refresh_once`), is not here: the Rust desk reads this
//! store directly, and `data/observe/surface_snapshot.json` has its own
//! producer (`data_jobs/surface_refresh.py`, every two minutes).
//!
//! Every function mirrors its Python original's rules, decimal text included;
//! where this port reads its input differently it says so on the function.

use std::cmp::Ordering;
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Map, Value, json};

use crate::py::{
    fromisoformat, fromisoformat_utc, isoformat_utc, kst_date, kst_date_of, py_str, truthy,
};
use crate::pydec::PyDec;
use crate::snapshot::{PositionEvent, StoredSnapshot};

/// `capital_snapshot.v1`.
pub const CAPITAL_SNAPSHOT_SCHEMA: &str = "capital_snapshot.v1";
/// `capital_flow.v1`.
pub const CAPITAL_FLOW_SCHEMA: &str = "capital_flow.v1";
/// `toss_pnl_sample.v1`.
pub const PNL_SAMPLE_SCHEMA: &str = "toss_pnl_sample.v1";
/// `toss_entry_review.v1`.
pub const ENTRY_REVIEW_SCHEMA: &str = "toss_entry_review.v1";
/// `toss_order.v1`.
pub const ORDER_SCHEMA: &str = "toss_order.v1";
/// `analyze_symbol_job.v1`.
pub const ANALYSIS_JOB_SCHEMA: &str = "analyze_symbol_job.v1";
/// `CAPITAL_FLOW_MIN_KRW`: a smaller net cash change is not an event.
pub const CAPITAL_FLOW_MIN_KRW: &str = "10000";
/// `CAPITAL_FX_MAX_AGE_SEC`: six hours.
pub const CAPITAL_FX_MAX_AGE_US: i64 = 6 * 3600 * 1_000_000;
/// How long after the FX week's close (Friday 17:00 New York) the last
/// quote's own instant may fall and still be the week's closing rate.
pub const CAPITAL_FX_CLOSE_GRACE_US: i64 = 15 * 60 * 1_000_000;

/// Whether a USD/KRW rate `fx_age_us` old at `now_us` converts USD cash, and
/// the capital snapshot's `fx.status`: `OK` (six hours at most), the week's
/// `MARKET_CLOSED_CLOSE` while the FX market is closed ([`fx_weekend_closure`]),
/// else `STALE`; `MISSING` without a positive rate.
pub fn fx_verdict(
    rate_positive: bool,
    fx_age_us: Option<i64>,
    now_us: i64,
) -> (bool, &'static str) {
    if !rate_positive {
        return (false, "MISSING");
    }
    let Some(age) = fx_age_us else {
        return (false, "STALE");
    };
    if age <= CAPITAL_FX_MAX_AGE_US {
        return (true, "OK");
    }
    // A quote from the last six hours before the FX week closed stands as
    // the closing rate while the market is closed.
    let as_of_us = now_us - age;
    let closing = fx_weekend_closure(now_us).is_some_and(|(start_us, _)| {
        as_of_us >= start_us - CAPITAL_FX_MAX_AGE_US
            && as_of_us <= start_us + CAPITAL_FX_CLOSE_GRACE_US
    });
    if closing {
        (true, "MARKET_CLOSED_CLOSE")
    } else {
        (false, "STALE")
    }
}

/// The FX week's closure the instant `now_us` falls in — Friday 17:00 to
/// Sunday 17:00 New York, as `(start_us, end_us)` in UTC µs — or `None` when
/// the market is open. USD/KRW does not trade then, so no quote is younger
/// than the closing one (대표님 2026-10-05: the closing rate stands through
/// the closure). Holidays are not modelled: the six-hour rule applies.
pub fn fx_weekend_closure(now_us: i64) -> Option<(i64, i64)> {
    use chrono::{Datelike, Duration, TimeZone, Weekday};
    use chrono_tz::America::New_York;
    let now = chrono::DateTime::from_timestamp_micros(now_us)?.with_timezone(&New_York);
    let back = match now.weekday() {
        Weekday::Fri => 0,
        Weekday::Sat => 1,
        Weekday::Sun => 2,
        _ => return None,
    };
    let friday = now.date_naive() - Duration::days(back);
    let start = New_York
        .from_local_datetime(&friday.and_hms_opt(17, 0, 0)?)
        .single()?;
    let end = New_York
        .from_local_datetime(&(friday + Duration::days(2)).and_hms_opt(17, 0, 0)?)
        .single()?;
    let (start_us, end_us) = (start.timestamp_micros(), end.timestamp_micros());
    (start_us <= now_us && now_us < end_us).then_some((start_us, end_us))
}

/// `_SETTLEMENT_LAG_MAX_DAYS`.
pub const SETTLEMENT_LAG_MAX_DAYS: i64 = 10;
/// The analysis job's provenance: the process that opens the review.
pub const ACTOR: &str = "stock-broker-view";

/// `parse_decimal(value)`: `None` / a boolean / an unparseable or non-finite
/// value is `None` (never 0).
pub fn parse_decimal(value: Option<&Value>) -> Option<PyDec> {
    match value? {
        Value::Null | Value::Bool(_) => None,
        other => PyDec::parse(py_str(other)?.trim()),
    }
}

/// `parse_decimal(value) or Decimal("0")` — a parsed zero is falsy in Python,
/// so it becomes `Decimal("0")` too (its exponent is dropped).
fn decimal_or_zero(value: Option<&Value>) -> PyDec {
    parse_decimal(value)
        .filter(|d| !d.is_zero())
        .unwrap_or_else(PyDec::zero)
}

/// `str(value)` of a present JSON value, `"None"` for an absent one.
fn py_str_of(value: Option<&Value>) -> String {
    value.and_then(py_str).unwrap_or_else(|| "None".to_string())
}

// ── orders ──────────────────────────────────────────────────────────────────

/// `parse_toss_order(raw)`: a Toss order → `toss_order.v1`, or `None`.
pub fn parse_toss_order(raw: &Value) -> Option<Value> {
    let map = raw.as_object()?;
    let order_id = map.get("orderId")?.as_str().filter(|id| !id.is_empty())?;
    map.get("symbol")?.as_str()?;
    let execution = map.get("execution").filter(|v| v.is_object());
    let get = |key: &str| map.get(key).cloned().unwrap_or(Value::Null);
    let exec = |key: &str| {
        execution
            .and_then(|e| e.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    };
    Some(json!({
        "schema_version": ORDER_SCHEMA,
        "order_id": order_id,
        "symbol": get("symbol"),
        "side": get("side"),
        "order_type": get("orderType"),
        "time_in_force": get("timeInForce"),
        "status": get("status"),
        "price": get("price"),
        "quantity": get("quantity"),
        "currency": get("currency"),
        "ordered_at": get("orderedAt"),
        "canceled_at": get("canceledAt"),
        "filled_quantity": exec("filledQuantity"),
        "average_filled_price": exec("averageFilledPrice"),
        "filled_amount": exec("filledAmount"),
        "commission": exec("commission"),
        "tax": exec("tax"),
        "filled_at": exec("filledAt"),
        "settlement_date": exec("settlementDate"),
    }))
}

/// `_orders_from_page(page)`: the order objects of one history page.
pub fn orders_from_page(page: &Value) -> Vec<Value> {
    page.get("result")
        .and_then(|result| result.get("orders"))
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter(|row| row.is_object()).cloned().collect())
        .unwrap_or_default()
}

/// `order_stamp(row)`: `filled_at`, else `ordered_at`; a time without an
/// offset is KST. µs since epoch.
pub fn order_stamp(row: &Value) -> Option<i64> {
    let raw = if truthy(row.get("filled_at")) {
        row.get("filled_at")
    } else {
        row.get("ordered_at")
    };
    let text = raw?.as_str().filter(|t| !t.is_empty())?;
    let (local, offset) = fromisoformat(&text.replace('Z', "+00:00"))?;
    Some(local - offset.unwrap_or(crate::py::KST_OFFSET_US))
}

// ── entry reviews ───────────────────────────────────────────────────────────

/// `_open_review`'s market rule: `US` when the symbol has a letter and is not
/// all digits, else `KR`.
pub fn review_market(symbol: &str) -> &'static str {
    let has_alpha = symbol.chars().any(char::is_alphabetic);
    let all_digits = !symbol.is_empty() && symbol.chars().all(|c| c.is_numeric());
    if has_alpha && !all_digits { "US" } else { "KR" }
}

/// The review `_open_review` writes for a first-seen position.
pub fn new_review(event: &PositionEvent, observed_at: &str) -> Value {
    json!({
        "schema_version": ENTRY_REVIEW_SCHEMA,
        "position_id": event.position_id,
        "symbol": event.symbol,
        "market": review_market(&event.symbol),
        "first_seen_at": observed_at,
        "entry_qty": event.after_quantity,
        "entry_avg": event.after_avg_entry,
        "scale_in_count": 0,
        "buy_score": null,
        "buy_score_status": "PENDING_ANALYSIS",
        "buy_score_frozen_at": null,
        "execution_authority": "ADVISORY_ONLY",
    })
}

/// `_mark_scale_in` on an existing review.
pub fn scaled_in(current: &Value, event: &PositionEvent, observed_at: &str) -> Value {
    let mut review = current.clone();
    let count = current
        .get("scale_in_count")
        .filter(|v| truthy(Some(v)))
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0);
    if let Value::Object(map) = &mut review {
        map.insert("scale_in_count".into(), json!(count + 1));
        map.insert("last_scale_in_at".into(), json!(observed_at));
        map.insert("last_scale_in_qty".into(), json!(event.after_quantity));
        map.insert("last_scale_in_avg".into(), json!(event.after_avg_entry));
    }
    review
}

/// `validate_analysis_symbol(market, symbol)`: the normalized symbol, or why not.
pub fn analysis_symbol(market: &str, symbol: &str) -> Result<String, String> {
    let normalized = if market == "US" {
        symbol.trim().to_uppercase()
    } else {
        symbol.trim().to_string()
    };
    let valid = match market {
        "KR" => normalized.len() == 6 && normalized.bytes().all(|b| b.is_ascii_digit()),
        "US" => {
            let bytes = normalized.as_bytes();
            (1..=6).contains(&bytes.len())
                && bytes[0].is_ascii_uppercase()
                && bytes[1..]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || matches!(b, b'.' | b'-'))
        }
        _ => false,
    };
    if valid {
        Ok(normalized)
    } else {
        Err(format!("{market} symbol grammar"))
    }
}

/// `submit_analyze_symbol(...)`: writes a `PENDING` `analyze_symbol_job.v1`
/// to `<state>/analysis_jobs/<request_id>.json` (atomic replace) — the queue
/// `data_jobs/company_analysis.py` drains, whatever the actor.
///
/// # Errors
///
/// The symbol is not the analysis grammar, or the file could not be written.
pub fn submit_analysis(
    state_dir: &Path,
    market: &str,
    symbol: &str,
    request_id: &str,
    requested_at: &str,
) -> Result<(), String> {
    let normalized = analysis_symbol(market, symbol)?;
    let fallback = if symbol.trim().is_empty() {
        normalized.clone()
    } else {
        symbol.trim().to_string()
    };
    let job = json!({
        "schema_version": ANALYSIS_JOB_SCHEMA,
        "request_id": request_id,
        "actor": ACTOR,
        "market": market,
        "symbol": normalized,
        "fallback_name": fallback,
        "requested_at": requested_at,
        "candidate_pin": null,
        "status": "PENDING",
        "started_at": null,
        "completed_at": null,
        "analysis_id": null,
        "analysis_revision": null,
        "evidence_set_id": null,
        "surface_snapshot": null,
        "detail": null,
    });
    let dir = state_dir.join("analysis_jobs");
    let target = dir.join(format!("{request_id}.json"));
    let text = serde_json::to_string_pretty(&job).map_err(|e| e.to_string())? + "\n";
    write_atomic(&target, text.as_bytes()).map_err(|error| format!("analysis job: {error}"))
}

/// Temp file in the same directory, flush, sync, rename over the target.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = target
        .parent()
        .ok_or_else(|| std::io::Error::other("no parent directory"))?;
    std::fs::create_dir_all(dir)?;
    let staging = dir.join(format!(
        ".{}.tmp-{}",
        target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::process::id()
    ));
    {
        let mut file = std::fs::File::create(&staging)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&staging, target)
}

// ── the daily P&L sample ────────────────────────────────────────────────────

const SAMPLE_MARKETS: [(&str, &str, &str); 2] = [("KR", "KRW", "krw"), ("US", "USD", "usd")];

fn snapshot_cash(doc: &Value, key: &str) -> Option<PyDec> {
    parse_strict(doc.get("cash")?.get(key)?)
}

/// A decimal the snapshot contract already checked (`_decimal`).
fn parse_strict(value: &Value) -> Option<PyDec> {
    PyDec::parse(value.as_str()?)
}

/// `sample_market_values(snapshot)`: per market, that currency's cash + that
/// market's holdings in that currency = the market's NAV (no conversion).
pub fn sample_market_values(snapshot: &StoredSnapshot) -> Value {
    let positions = snapshot
        .doc
        .get("positions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let has_cash = snapshot.doc.get("cash").is_some_and(|c| !c.is_null());
    let mut out = Map::new();
    for (market, currency, cash_key) in SAMPLE_MARKETS {
        let rows: Vec<&Value> = positions
            .iter()
            .filter(|p| p.get("market").and_then(Value::as_str) == Some(market))
            .collect();
        let counted: Vec<&Value> = rows
            .iter()
            .copied()
            .filter(|p| p.get("currency").and_then(Value::as_str) == Some(currency))
            .collect();
        let holdings = counted.iter().fold(PyDec::zero(), |acc, p| {
            let amount = p
                .pointer("/market_value/amount")
                .and_then(parse_strict)
                .unwrap_or_else(PyDec::zero);
            acc.add(&amount)
        });
        let cash = if has_cash {
            snapshot_cash(&snapshot.doc, cash_key)
        } else {
            None
        };
        let nav = cash.as_ref().map(|c| c.add(&holdings));
        out.insert(
            market.to_string(),
            json!({
                "currency": currency,
                "cash": cash.as_ref().map(ToString::to_string),
                "holdings": holdings.to_string(),
                "holding_count": counted.len(),
                "excluded_count": rows.len() - counted.len(),
                "nav": nav.as_ref().map(ToString::to_string),
                "blank_reason": if nav.is_some() { Value::Null } else {
                    json!(format!("{currency} 예수금 판독 실패 — 0 으로 강등하지 않고 NAV 를 만들지 않습니다."))
                },
            }),
        );
    }
    Value::Object(out)
}

/// `write_daily_pnl_sample`'s document; the KST day is its key.
pub fn pnl_sample(snapshot: &StoredSnapshot) -> Option<(String, Value)> {
    let day = kst_date_of(&snapshot.observed_at)?;
    let doc = &snapshot.doc;
    let positions = doc.get("positions").and_then(Value::as_array);
    let mut markets: Vec<String> = positions
        .map(|rows| {
            rows.iter()
                .filter_map(|p| p.get("market").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    markets.sort();
    markets.dedup();
    let sample = json!({
        "schema_version": PNL_SAMPLE_SCHEMA,
        "kst_date": day,
        "observed_at": snapshot.observed_at,
        "snapshot_id": snapshot.snapshot_id,
        "position_count": positions.map_or(0, Vec::len),
        "totals": doc.get("totals").cloned().unwrap_or(Value::Null),
        "cash": doc.get("cash").cloned().unwrap_or(Value::Null),
        "markets": markets,
        "market_values": sample_market_values(snapshot),
    });
    Some((day, sample))
}

// ── STR-1 capital ───────────────────────────────────────────────────────────

/// A USD/KRW read: `Decimal(str(rate))` and the exchange's last-trade time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsdKrw {
    /// The rate.
    pub rate: PyDec,
    /// `market_time_utc`, when Yahoo gave one.
    pub as_of: Option<String>,
}

/// Python `round(age, 1)` of a float, as the JSON number it writes.
fn round_one(age_us: i64) -> Value {
    let seconds = age_us as f64 / 1_000_000.0;
    let rounded: f64 = format!("{seconds:.1}").parse().unwrap_or(seconds);
    serde_json::Number::from_f64(rounded).map_or(Value::Null, Value::Number)
}

/// `build_capital_snapshot(snapshot, observed_at, usdkrw, usdkrw_as_of)`.
pub fn capital_snapshot(snapshot: &StoredSnapshot, fx: Option<&UsdKrw>) -> Option<Value> {
    let doc = &snapshot.doc;
    let holdings = doc
        .get("totals")
        .filter(|t| !t.is_null())
        .and_then(|t| t.get("market_krw"))
        .and_then(parse_strict);
    let has_cash = doc.get("cash").is_some_and(|c| !c.is_null());
    let cash_krw = if has_cash {
        snapshot_cash(doc, "krw")
    } else {
        None
    };
    let cash_usd = if has_cash {
        snapshot_cash(doc, "usd")
    } else {
        None
    };
    let (now_us, _) = fromisoformat_utc(&snapshot.observed_at)?;
    let rate = fx.map(|fx| &fx.rate);
    let fx_age_us = fx
        .and_then(|fx| fx.as_of.as_deref())
        .filter(|t| !t.is_empty())
        .and_then(fromisoformat_utc)
        .map(|(at, _)| now_us - at);
    let rate_positive = rate.is_some_and(PyDec::is_positive);
    let (fx_usable, fx_status) = fx_verdict(rate_positive, fx_age_us, now_us);
    let mut cash_usd_krw: Option<PyDec> = None;
    let mut nav: Option<PyDec> = None;
    let (status, blank_reason) = match (&holdings, &cash_krw, &cash_usd) {
        (None, _, _) | (_, None, _) => (
            "INCOMPLETE",
            Some("토스 스냅샷에 예수금 또는 보유 평가액이 없어 NAV 를 만들지 않습니다."),
        ),
        (_, _, None) => (
            "USD_CASH_UNKNOWN",
            Some("USD 예수금 판독 실패 — 0 으로 강등하지 않고 NAV 를 만들지 않습니다."),
        ),
        (Some(_), Some(_), Some(usd)) if !usd.is_zero() && !fx_usable => (
            "FX_UNUSABLE",
            Some("USD/KRW 환율이 없거나 6시간을 넘겨 USD 예수금을 원화로 환산하지 않습니다."),
        ),
        (Some(holdings), Some(krw), Some(usd)) => {
            let converted = if usd.is_zero() {
                PyDec::zero()
            } else {
                // `convert_usd_to_krw`: usable here means a positive rate.
                usd.mul(rate.expect("fx_usable implies a rate"))
            };
            nav = Some(krw.add(&converted).add(holdings));
            cash_usd_krw = Some(converted);
            ("OK", None)
        }
    };
    let text = |d: &Option<PyDec>| d.as_ref().map(ToString::to_string);
    Some(json!({
        "schema_version": CAPITAL_SNAPSHOT_SCHEMA,
        "kst_date": kst_date_of(&snapshot.observed_at)?,
        "observed_at": snapshot.observed_at,
        "snapshot_id": snapshot.snapshot_id,
        "status": status,
        "blank_reason": blank_reason,
        "nav_krw": text(&nav),
        "components": {
            "cash_krw": text(&cash_krw),
            "cash_usd": text(&cash_usd),
            "cash_usd_krw": text(&cash_usd_krw),
            "holdings_krw": text(&holdings),
        },
        "fx": {
            "pair": "USD/KRW",
            "rate": rate.map(ToString::to_string),
            "as_of": fx.and_then(|fx| fx.as_of.clone()),
            "age_sec": fx_age_us.map_or(Value::Null, round_one),
            "status": fx_status,
        },
        "position_count": doc.get("positions").and_then(Value::as_array).map_or(0, Vec::len),
    }))
}

fn settlement_date(row: &Value) -> Option<String> {
    let raw = row.get("settlement_date")?.as_str()?;
    (raw.chars().count() >= 10).then(|| raw.chars().take(10).collect())
}

fn window_verdict(row: &Value, after: &str, through: &str) -> &'static str {
    if let Some(settled) = settlement_date(row) {
        return if after < settled.as_str() && settled.as_str() <= through {
            "in"
        } else {
            "out"
        };
    }
    let Some(stamp) = order_stamp(row) else {
        return "unknown";
    };
    let Some(filled_day) =
        kst_date(stamp).and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
    else {
        return "unknown";
    };
    let (Ok(after_day), Ok(through_day)) = (
        NaiveDate::parse_from_str(after, "%Y-%m-%d"),
        NaiveDate::parse_from_str(through, "%Y-%m-%d"),
    ) else {
        return "unknown";
    };
    if filled_day > through_day {
        return "out";
    }
    if filled_day + chrono::Duration::days(SETTLEMENT_LAG_MAX_DAYS) <= after_day {
        return "out";
    }
    "unknown"
}

/// `settled_cash_flow_krw(orders, after, through)` → `(amount, basis)`.
pub fn settled_cash_flow_krw(
    orders: &[Value],
    after: &str,
    through: &str,
) -> (Option<PyDec>, &'static str) {
    let mut total = PyDec::zero();
    for row in orders {
        let Some(filled) = parse_decimal(row.get("filled_amount")).filter(|f| !f.is_zero()) else {
            continue;
        };
        match window_verdict(row, after, through) {
            "out" => continue,
            "unknown" => return (None, "missing_settlement_date"),
            _ => {}
        }
        let currency = if truthy(row.get("currency")) {
            py_str_of(row.get("currency")).to_uppercase()
        } else {
            "KRW".to_string()
        };
        if currency == "USD" {
            continue;
        }
        if currency != "KRW" {
            return (None, "unsupported_currency");
        }
        let fees = decimal_or_zero(row.get("commission")).add(&decimal_or_zero(row.get("tax")));
        let side = if truthy(row.get("side")) {
            py_str_of(row.get("side")).to_uppercase()
        } else {
            String::new()
        };
        match side.as_str() {
            "SELL" => total = total.add(&filled.sub(&fees)),
            "BUY" => total = total.sub(&filled.add(&fees)),
            _ => return (None, "unsupported_currency"),
        }
    }
    (Some(total), "settlement_date")
}

fn component(doc: &Value, key: &str) -> Option<PyDec> {
    let components = doc.get("components").filter(|c| truthy(Some(c)))?;
    parse_decimal(components.get(key))
}

fn str_or_empty(value: Option<&Value>) -> String {
    if truthy(value) {
        py_str_of(value)
    } else {
        String::new()
    }
}

/// `detect_capital_flow(previous, current, orders)` → `(event, reason)`.
pub fn detect_capital_flow(
    previous: Option<&Value>,
    current: &Value,
    orders: &[Value],
) -> (Option<Value>, &'static str) {
    let Some(previous) = previous.filter(|p| p.is_object()) else {
        return (None, "no_previous_snapshot");
    };
    let (Some(prev_cash), Some(curr_cash)) = (
        component(previous, "cash_krw"),
        component(current, "cash_krw"),
    ) else {
        return (None, "missing_cash_krw");
    };
    let after = str_or_empty(previous.get("kst_date"));
    let through = str_or_empty(current.get("kst_date"));
    if after.is_empty() || through.is_empty() || after >= through {
        return (None, "invalid_window");
    }
    let (settled, basis) = settled_cash_flow_krw(orders, &after, &through);
    let Some(settled) = settled else {
        return (None, basis);
    };
    let net = curr_cash.sub(&prev_cash).sub(&settled);
    let minimum = PyDec::parse(CAPITAL_FLOW_MIN_KRW).unwrap_or_else(PyDec::zero);
    if net.abs().cmp_value(&minimum) == Ordering::Less {
        return (None, "below_threshold");
    }
    let (Some(prev_usd), Some(curr_usd)) = (
        component(previous, "cash_usd"),
        component(current, "cash_usd"),
    ) else {
        return (None, "missing_cash_usd");
    };
    if !curr_usd.eq_value(&prev_usd) {
        return (None, "fx_conversion_unresolved");
    }
    let key = format!("{after}->{through}");
    (
        Some(json!({
            "schema_version": CAPITAL_FLOW_SCHEMA,
            "flow_key": key,
            "flow_id": format!("{key}#1"),
            "revision": 1,
            "kind": if net.is_positive() { "CAPITAL_DEPOSIT" } else { "CAPITAL_WITHDRAWAL" },
            "amount_krw": net.to_string(),
            "from_date": after,
            "to_date": through,
            "cash_krw_before": prev_cash.to_string(),
            "cash_krw_after": curr_cash.to_string(),
            "settled_trade_cash_krw": settled.to_string(),
            "attribution_basis": basis,
            "observed_at": current.get("observed_at").cloned().unwrap_or(Value::Null),
        })),
        basis,
    )
}

/// `_flow_key(row)`.
pub fn flow_key(row: &Value) -> String {
    match row.get("flow_key") {
        Some(Value::String(key)) if !key.is_empty() => key.clone(),
        _ => format!(
            "{}->{}",
            py_str_of(row.get("from_date")),
            py_str_of(row.get("to_date"))
        ),
    }
}

fn revision(row: &Value) -> i64 {
    let value = row.get("revision");
    if !truthy(value) {
        return 1;
    }
    match value {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(1),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(1),
        Some(Value::Bool(true)) => 1,
        _ => 1,
    }
}

/// `record_capital_flow(event)` decided against the rows already stored:
/// the row to append, or `None` (same key and amount — idempotent — or an
/// unusable key). The caller stamps `at_utc` and appends.
pub fn capital_flow_row(event: &Value, existing: &[Value]) -> Option<(String, Value)> {
    let key = flow_key(event);
    if key.is_empty() || key.contains("None") {
        return None;
    }
    let mut latest: Option<&Value> = None;
    for row in existing.iter().filter(|row| flow_key(row) == key) {
        if latest.is_none_or(|kept| revision(row) >= revision(kept)) {
            latest = Some(row);
        }
    }
    let mut row = event.as_object().cloned().unwrap_or_default();
    let number = match latest {
        Some(latest) => {
            if py_str_of(latest.get("amount_krw")) == py_str_of(event.get("amount_krw")) {
                return None;
            }
            let next = revision(latest) + 1;
            row.insert("revision".into(), json!(next));
            row.insert("supersedes_revision".into(), json!(revision(latest)));
            next
        }
        None => revision(event),
    };
    row.insert("flow_key".into(), json!(key));
    row.insert("flow_id".into(), json!(format!("{key}#{number}")));
    Some((key, Value::Object(row)))
}

// ── buy-score freeze ────────────────────────────────────────────────────────

/// What `freeze_pending_buy_scores` reads of one instrument's analysis.
///
/// The Python consumer loads the instrument's current analysis
/// (`CompanyAnalysisStore.load`, the analysis lake's `analysis_deep.v1`) and
/// runs `build_horizon_decision_scores(analysis)` itself. This port reads the
/// stored result of that same function for that same analysis — the
/// `company_analysis_scores.v1` document in the lake's `analysis_scores.v1`
/// (`data_jobs/analysis_scores.py`, called with `decision_cutoff =
/// pit_cutoff`, which leaves every score unchanged) — and uses it only when
/// its `analysis.analysis_id` is the current analysis's. A score document that
/// lags its analysis gives no current score this cycle (nothing is frozen
/// from a stale one); the next cycle after the score job runs does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnalysisRead {
    /// Whether a current analysis is stored and parsed.
    pub present: bool,
    /// `analysis.pit_cutoff`.
    pub pit_cutoff: Option<String>,
    /// `_score_payload(analysis)` when the stored scores match the analysis.
    pub current: Option<Map<String, Value>>,
}

/// Reads the current analysis of `market`/`symbol` and its stored scores from the analysis lake
/// (`<data>/lake/analysis`: `analysis_deep` and `analysis_scores`).
///
/// An instrument with nothing stored (or a market the lake does not hold) reads as no analysis;
/// a lake that cannot be read now is an error — never "no analysis", which would rewrite the
/// review's `entry_style` from a read failure.
pub fn read_analysis(
    analysis_lake: &Path,
    market: &str,
    symbol: &str,
) -> Result<AnalysisRead, String> {
    let safe = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            && !s.contains("..")
    };
    let market = market.to_uppercase();
    let symbol = symbol.trim();
    if !matches!(market.as_str(), "KR" | "US") || !safe(symbol) {
        return Ok(AnalysisRead::default());
    }
    let lake_error = |error: stock_analysis::AnalysisError| format!("analysis lake: {error}");
    let doc = stock_analysis::deep::DeepCache::global()
        .get(analysis_lake, &market, symbol)
        .map_err(lake_error)?;
    let Some(analysis) = doc
        .and_then(|doc| serde_json::from_str::<Value>(&doc.text).ok())
        .filter(Value::is_object)
    else {
        return Ok(AnalysisRead::default());
    };
    let analysis_id = analysis.get("analysis_id").and_then(Value::as_str);
    let pit_cutoff = analysis
        .get("pit_cutoff")
        .and_then(Value::as_str)
        .map(str::to_string);
    let scores = stock_analysis::scores::get(analysis_lake, &market, symbol)
        .map_err(lake_error)?
        .and_then(|row| serde_json::from_str::<Value>(&row.document).ok());
    let current = scores.and_then(|scores| {
        let stored_id = scores.pointer("/analysis/analysis_id")?.as_str()?;
        if Some(stored_id) != analysis_id {
            return None;
        }
        let swing = scores
            .pointer("/horizon_decision_scores/scores/SWING")?
            .as_object()?;
        let score = swing.get("score").cloned().unwrap_or(Value::Null);
        let status = if score.is_null() {
            match swing.get("status") {
                Some(status) if truthy(Some(status)) => py_str_of(Some(status)),
                _ => "INSUFFICIENT_DATA".to_string(),
            }
        } else {
            "SCORED".to_string()
        };
        let mut out = Map::new();
        out.insert("status".into(), json!(status));
        out.insert("score".into(), score);
        out.insert(
            "grade".into(),
            swing.get("grade").cloned().unwrap_or(Value::Null),
        );
        out.insert("horizon".into(), json!("SWING"));
        out.insert(
            "analysis_id".into(),
            analysis.get("analysis_id").cloned().unwrap_or(Value::Null),
        );
        out.insert(
            "analysis_revision".into(),
            analysis.get("revision").cloned().unwrap_or(Value::Null),
        );
        out.insert(
            "pit_cutoff".into(),
            analysis.get("pit_cutoff").cloned().unwrap_or(Value::Null),
        );
        Some(out)
    });
    Ok(AnalysisRead {
        present: true,
        pit_cutoff,
        current,
    })
}

/// `classify_entry_style(first_seen_at, analysis_pit, has_thesis=False)`.
/// (Python raises comparing a naive with an aware time; this port calls that
/// pair `UNKNOWN`.)
pub fn entry_style(first_seen_at: Option<&str>, analysis_pit: Option<&str>) -> &'static str {
    let (Some(seen), Some(pit)) = (
        first_seen_at.filter(|s| !s.is_empty()),
        analysis_pit.filter(|s| !s.is_empty()),
    ) else {
        return "UNKNOWN";
    };
    let parse = |text: &str| fromisoformat(&text.replace('Z', "+00:00"));
    let (Some((seen_local, seen_offset)), Some((pit_local, pit_offset))) =
        (parse(seen), parse(pit))
    else {
        return "UNKNOWN";
    };
    let ordered = match (seen_offset, pit_offset) {
        (Some(a), Some(b)) => (pit_local - b) <= (seen_local - a),
        (None, None) => pit_local <= seen_local,
        _ => return "UNKNOWN",
    };
    if ordered { "PLANNED" } else { "UNKNOWN" }
}

/// `freeze_pending_buy_scores` for one review.
pub fn freeze_review(review: &Value, analysis: &AnalysisRead, now_us: i64) -> Value {
    let mut out = review.as_object().cloned().unwrap_or_default();
    if let Some(current) = &analysis.current {
        out.insert("stock_score".into(), current["score"].clone());
        out.insert("stock_score_status".into(), current["status"].clone());
        out.insert("stock_score_grade".into(), current["grade"].clone());
        out.insert(
            "stock_score_analysis_id".into(),
            current["analysis_id"].clone(),
        );
        let frozen = review.get("buy_score_status").and_then(Value::as_str) == Some("FROZEN");
        if !frozen && !current["score"].is_null() {
            out.insert("buy_score".into(), current["score"].clone());
            out.insert("buy_score_status".into(), json!("FROZEN"));
            out.insert("buy_score_grade".into(), current["grade"].clone());
            out.insert("buy_score_horizon".into(), json!("SWING"));
            out.insert("buy_score_frozen_at".into(), json!(isoformat_utc(now_us)));
            out.insert(
                "buy_score_analysis_id".into(),
                current["analysis_id"].clone(),
            );
            out.insert(
                "buy_score_analysis_revision".into(),
                current["analysis_revision"].clone(),
            );
        }
    }
    let seen = str_or_empty(review.get("first_seen_at"));
    let pit = if analysis.present {
        analysis.pit_cutoff.clone()
    } else {
        None
    };
    out.insert(
        "entry_style".into(),
        json!(entry_style(
            (!seen.is_empty()).then_some(seen.as_str()),
            pit.as_deref()
        )),
    );
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_rule_and_symbol_grammar() {
        assert_eq!(review_market("005930"), "KR");
        assert_eq!(review_market("AAPL"), "US");
        assert_eq!(review_market("0091C0"), "US", "the Python rule, kept");
        assert_eq!(analysis_symbol("US", "brk.a").unwrap(), "BRK.A");
        assert!(analysis_symbol("KR", "0091C0").is_err());
    }

    #[test]
    fn a_zero_fee_drops_its_exponent_like_python() {
        let rows = vec![json!({
            "filled_amount": "1000000.00", "commission": "0.00", "tax": "0",
            "currency": "KRW", "side": "BUY", "settlement_date": "2026-09-25",
        })];
        let (amount, basis) = settled_cash_flow_krw(&rows, "2026-09-24", "2026-09-25");
        assert_eq!(basis, "settlement_date");
        assert_eq!(amount.unwrap().to_string(), "-1000000.00");
    }

    #[test]
    fn entry_style_orders_instants() {
        assert_eq!(
            entry_style(
                Some("2026-09-22T00:00:00+00:00"),
                Some("2026-09-21T23:00:00Z")
            ),
            "PLANNED"
        );
        assert_eq!(
            entry_style(
                Some("2026-09-22T00:00:00+00:00"),
                Some("2026-09-22T09:00:01+09:00")
            ),
            "UNKNOWN"
        );
        assert_eq!(
            entry_style(None, Some("2026-09-22T00:00:00+00:00")),
            "UNKNOWN"
        );
    }
}
