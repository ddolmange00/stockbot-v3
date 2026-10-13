//! The registered-stock perp consensus axis, `external_position_consensus`
//! (`stockbot/surface/desk_sections/live_axes.py` `_stock_whale_live`, `_stock_whale_blank` and
//! `_ownership_registration_rows`; the provider `stockbot/analysis/stock_whale_positions.py`;
//! the US watchlist read `stockbot/shared/watchlist.py`).
//!
//! # The registration set
//!
//! The KR rows of the frozen desk `watchlist` section (deduplicated by market and symbol; a row
//! without a market is `KR`) plus the active symbols of the US watchlist curation store beside
//! the state directory (`<state_dir>/../us/state/watchlist.json`). A missing US file is the normal
//! empty set. A damaged one — anything the Python store refuses to load — contributes no symbol
//! and the registration error `US 워치리스트 손상: UNREADABLE: WatchlistStoreError: …` (the Python
//! job discards that error; the rows are what the axis reads).
//!
//! # The axis
//!
//! Each registered symbol is mapped to a Hyperliquid HIP-3 asset of the `xyz` dex: the three KR
//! names of a fixed table, a US ticker only when the dex's `meta` universe lists it — never a
//! synthesized asset. With at least one mapping the public leaderboard is read and the 24
//! largest accounts worth at least 250,000 USD are kept; for each, its `xyz` positions
//! (`clearinghouseState`) and its last six hours of fills (`userFillsByTime`) are read and
//! aggregated per registered symbol. A wallet whose read fails is named in `errors` and the
//! status says `PARTIAL`; a read that fails the whole axis (the leaderboard) is the blank naming
//! the exception (`주식 고래 조회 실패(ReadTimeout).`).
//!
//! # One-shot
//!
//! The Python provider kept the previous cycle's net notional to report a change; the desk job
//! ran it in a fresh process every time, so that baseline was always empty and
//! `delta_net_notional_usd` always `null` — as here.
//!
//! # Numbers
//!
//! As Python computed them: a value read from an answer is a float (`float()` of the text, kept
//! when finite), a sum over no position is the integer `0` (Python's `sum` of nothing), a sum
//! over some is CPython's compensated float sum, counts are integers.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Datelike, NaiveDate, Utc, Weekday};
use serde_json::{Map, Value, json};
use stock_data::screen::pyf::py_sum;
use stock_stream::tape::QuoteApi;

use super::clock::iso_utc;
use super::{DeskContext, PublicJson};
use crate::legacy_import::desk_projection::pyv::{
    float_py, float_value, number, py_eq, str_or_empty,
};
use crate::legacy_import::py::{
    py_clip, py_repr, py_str, py_str_repr, py_strip, truthy, truthy_opt,
};

/// `stock_whale_positions.LEADERBOARD_URL` (a GET without a query).
pub const LEADERBOARD_URL: &str = "https://stats-data.hyperliquid.xyz/Mainnet/leaderboard";
/// `stock_whale_positions.INFO_URL` (every POST: `meta`, `clearinghouseState`,
/// `userFillsByTime`).
pub const INFO_URL: &str = "https://api.hyperliquid.xyz/info";
/// `stock_whale_positions.STOCK_WHALE_SCHEMA`.
pub const STOCK_WHALE_SCHEMA: &str = "external_position_consensus.v1";
/// The provider's request timeout (`_http_fetch`, `timeout=30.0`).
pub const WHALE_TIMEOUT: Duration = Duration::from_secs(30);
/// The accounts read (`StockWhalePositionProvider(max_accounts=24)`).
pub const MAX_ACCOUNTS: usize = 24;
/// The smallest account read, USD (`StockWhalePositionProvider(min_account_value=250_000.0)`).
pub const MIN_ACCOUNT_VALUE: f64 = 250_000.0;

/// The fills look-back of one wallet (`6 * 3600` seconds), in milliseconds.
const FILLS_LOOKBACK_MS: i64 = 6 * 3_600 * 1_000;
const SOURCE: &str = "Hyperliquid public leaderboard + xyz clearinghouseState";
const SOURCE_TYPE: &str = "HL_HIP3_PERP";
const DISCLAIMER: &str = "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다.";
const NOTHING_REGISTERED: &str = "등록된 주식 심볼이 없어 고래 추적 대상을 만들 수 없습니다.";
/// `stock_whale_positions._KR_HIP3`: KR code, display name, HIP-3 asset.
const KR_HIP3: [(&str, &str, &str); 3] = [
    ("005930", "삼성전자", "xyz:SMSN"),
    ("000660", "SK하이닉스", "xyz:SKHX"),
    ("005380", "현대차", "xyz:HYUNDAI"),
];

/// `live_axes._stock_whale_blank(reason, status=…)`: the axis without a reading, and why (the
/// same value as the desk projection's own `stock_whale_blank`).
pub fn stock_whale_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": STOCK_WHALE_SCHEMA,
        "status": status,
        "as_of": null,
        "source": SOURCE,
        "source_type": SOURCE_TYPE,
        "rows": [],
        "registered_symbols": [],
        "unmapped_symbols": [],
        "attempted_wallets": 0,
        "successful_wallets": 0,
        "errors": [],
        "blank_reason": reason,
        "disclaimer": DISCLAIMER,
    })
}

/// `live_axes._stock_whale_live` in a one-shot run (no process cache, a fresh provider): the
/// large-account HIP-3 positions of the registered stocks (module doc), the `EMPTY` blank when
/// no row carries a symbol, or the blank naming the exception that failed the read.
pub async fn stock_whale_live<H: PublicJson, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    registered_rows: &[Value],
) -> Value {
    let any_symbol = registered_rows.iter().any(|row| {
        row.as_object()
            .is_some_and(|row| truthy_opt(row.get("symbol")))
    });
    if !any_symbol {
        return stock_whale_blank(NOTHING_REGISTERED, "EMPTY");
    }
    let now = ctx.now();
    match snapshot(&ctx.http, registered_rows, now).await {
        Ok(section) => section,
        Err(kind) => stock_whale_blank(&format!("주식 고래 조회 실패({kind})."), "UNAVAILABLE"),
    }
}

/// `live_axes._ownership_registration_rows`: the KR rows (each a copy of its source row with the
/// normalized `symbol` and `market`) followed by the US watchlist's active symbols not already
/// registered as `("US", symbol)`, and the registration error (the KR section's own error, the
/// damaged US file), clipped as Python clipped it; `None` without one (module doc).
pub fn ownership_registration_rows(
    kr_rows: &[Value],
    state_dir: &Path,
    kr_error: Option<&Value>,
) -> (Vec<Value>, Option<String>) {
    let mut rows = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    for source in kr_rows {
        let Value::Object(source) = source else {
            continue;
        };
        let symbol = upper_strip(&str_or_empty(source.get("symbol")));
        if symbol.is_empty() {
            continue;
        }
        let market = match source.get("market") {
            Some(market) if truthy(market) => upper_strip(&py_str(market)),
            _ => "KR".to_owned(),
        };
        if !seen.insert((market.clone(), symbol.clone())) {
            continue;
        }
        let mut row = source.clone();
        row.insert("symbol".to_owned(), Value::String(symbol));
        row.insert("market".to_owned(), Value::String(market));
        rows.push(Value::Object(row));
    }
    // `us_context_roots`: the US state root beside the KR one (`<data>/us/state`).
    let us_state_dir = state_dir
        .parent()
        .unwrap_or(state_dir)
        .join("us")
        .join("state");
    let (mut symbols, unreadable) = match read_us_watchlist_symbols(&us_state_dir) {
        Ok(symbols) => (symbols, None),
        Err(note) => (Vec::new(), Some(note)),
    };
    symbols.sort();
    for symbol in symbols {
        let normalized = upper_strip(&symbol);
        if normalized.is_empty() || !seen.insert(("US".to_owned(), normalized.clone())) {
            continue;
        }
        rows.push(json!({
            "symbol": normalized,
            "name": normalized,
            "market": "US",
            "registration_source": "US_WATCHLIST",
        }));
    }
    let mut errors = Vec::new();
    if let Some(error) = kr_error.filter(|error| truthy(error)) {
        errors.push(py_clip(&py_str(error), 300));
    }
    if let Some(note) = unreadable {
        errors.push(py_clip(&format!("US 워치리스트 손상: {note}"), 300));
    }
    let error = py_clip(&errors.join(" | "), 300);
    (rows, (!error.is_empty()).then_some(error))
}

/// Python `str.strip().upper()`.
fn upper_strip(text: &str) -> String {
    py_strip(text).to_uppercase()
}

// ── the provider (`StockWhalePositionProvider.snapshot`) ─────────────────────────────────────────

/// One registered symbol's HIP-3 asset (`stock_asset_mapping`).
struct Mapping {
    symbol: String,
    name: String,
    asset: String,
}

/// One position of a target asset (`parse_target_positions`).
struct Position {
    address: String,
    asset: String,
    long: bool,
    notional_usd: f64,
    entry_price: Option<f64>,
    mark_price: Option<f64>,
    unrealized_pnl: Option<f64>,
    liquidation_price: Option<f64>,
    leverage: Option<f64>,
}

impl Position {
    fn to_value(&self) -> Value {
        json!({
            "address": self.address,
            "asset": self.asset,
            "side": if self.long { "LONG" } else { "SHORT" },
            "notional_usd": float_value(Some(self.notional_usd)),
            "entry_price": float_value(self.entry_price),
            "mark_price": float_value(self.mark_price),
            "unrealized_pnl": float_value(self.unrealized_pnl),
            "liquidation_price": float_value(self.liquidation_price),
            "leverage": float_value(self.leverage),
        })
    }
}

/// One fill of a target asset (`parse_target_fills`).
struct Fill {
    address: String,
    asset: String,
    side: String,
    direction: String,
    price: f64,
    size: f64,
    notional_usd: f64,
    time_ms: i64,
    closed_pnl: Option<f64>,
    crossed: bool,
}

impl Fill {
    fn to_value(&self) -> Value {
        json!({
            "address": self.address,
            "asset": self.asset,
            "side": self.side,
            "direction": self.direction,
            "price": float_value(Some(self.price)),
            "size": float_value(Some(self.size)),
            "notional_usd": float_value(Some(self.notional_usd)),
            "time_ms": self.time_ms,
            "closed_pnl": float_value(self.closed_pnl),
            "crossed": self.crossed,
        })
    }
}

/// A Python `sum(...)` of floats: the integer `0` when nothing was summed, else CPython's
/// compensated float sum.
#[derive(Clone, Copy)]
enum PySum {
    Zero,
    Float(f64),
}

impl PySum {
    fn of(values: impl IntoIterator<Item = f64>) -> PySum {
        let values: Vec<f64> = values.into_iter().collect();
        if values.is_empty() {
            PySum::Zero
        } else {
            PySum::Float(py_sum(values))
        }
    }

    fn as_f64(self) -> f64 {
        match self {
            PySum::Zero => 0.0,
            PySum::Float(value) => value,
        }
    }

    /// `self - other`: the integer `0` only when both are.
    fn minus(self, other: PySum) -> PySum {
        match (self, other) {
            (PySum::Zero, PySum::Zero) => PySum::Zero,
            _ => PySum::Float(self.as_f64() - other.as_f64()),
        }
    }

    fn value(self) -> Value {
        match self {
            PySum::Zero => Value::from(0),
            PySum::Float(value) => float_value(Some(value)),
        }
    }
}

/// `StockWhalePositionProvider.snapshot` (module doc); `Err` = the exception name of what Python
/// let escape the provider (the leaderboard read, its shape, a registered row that is no
/// mapping).
async fn snapshot<H: PublicJson>(
    http: &H,
    registered_rows: &[Value],
    now: DateTime<Utc>,
) -> Result<Value, &'static str> {
    let observed = iso_utc(now);
    let mut errors: Vec<String> = Vec::new();
    let (available, universe_error) = venue_assets(http).await;
    if let Some(error) = &universe_error {
        errors.push(error.clone());
    }
    let mut mappings: Vec<Mapping> = Vec::new();
    let mut unmapped: Vec<String> = Vec::new();
    let mut unmapped_reasons = Map::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for row in registered_rows {
        // `row.get(...)` raises on a row that is no mapping.
        let Value::Object(row) = row else {
            return Err("AttributeError");
        };
        let symbol = upper_strip(&str_or_empty(row.get("symbol")));
        if symbol.is_empty() || !seen.insert(symbol.clone()) {
            continue;
        }
        let name = Some(str_or_empty(row.get("name"))).filter(|name| !name.is_empty());
        match stock_asset_mapping(&symbol, name, available.as_ref()) {
            Some(mapping) => mappings.push(mapping),
            None => {
                let reason = if available.is_none() && is_us_symbol(&symbol) {
                    "VENUE_UNIVERSE_UNAVAILABLE"
                } else {
                    "NO_LISTED_HIP3_ASSET"
                };
                unmapped_reasons.insert(symbol.clone(), json!(reason));
                unmapped.push(symbol);
            }
        }
    }
    unmapped.sort();
    if mappings.is_empty() {
        let (status, reason) = match &universe_error {
            Some(error) => (
                "UNAVAILABLE",
                format!("xyz 상장 자산 목록 조회 실패({error}) — 매핑 확인 불가."),
            ),
            None => (
                "EMPTY",
                "등록 종목 중 Hyperliquid HIP-3 매핑 가능 심볼이 없습니다.".to_owned(),
            ),
        };
        return Ok(json!({
            "schema": STOCK_WHALE_SCHEMA,
            "status": status,
            "as_of": observed,
            "source": SOURCE,
            "source_type": SOURCE_TYPE,
            "rows": [],
            "registered_symbols": seen,
            "unmapped_symbols": unmapped,
            "unmapped_reasons": unmapped_reasons,
            "attempted_wallets": 0,
            "successful_wallets": 0,
            "successful_fill_wallets": 0,
            "errors": errors,
            "blank_reason": reason,
            "disclaimer": DISCLAIMER,
        }));
    }
    let leaderboard = http
        .get_json(LEADERBOARD_URL, &[], WHALE_TIMEOUT)
        .await
        .map_err(|error| error.kind())?;
    let accounts = select_large_accounts(&leaderboard)?;
    let targets: BTreeSet<&str> = mappings
        .iter()
        .map(|mapping| mapping.asset.as_str())
        .collect();
    let now_ms = now.timestamp_millis();
    let mut positions: Vec<Position> = Vec::new();
    let mut fills: Vec<Fill> = Vec::new();
    let mut successful = 0_usize;
    let mut fill_successful = 0_usize;
    for address in &accounts {
        // `address[:8]` of a checked `0x…` address (ASCII).
        let short = address.get(..8).unwrap_or(address);
        let state_body = json!({"type": "clearinghouseState", "user": address, "dex": "xyz"});
        let state = http
            .post_json(INFO_URL, &state_body, WHALE_TIMEOUT)
            .await
            .map_err(|error| error.kind())
            .and_then(|payload| parse_target_positions(&payload, address, &targets));
        match state {
            Ok(found) => {
                positions.extend(found);
                successful += 1;
            }
            Err(kind) => errors.push(format!("{short}:{kind}")),
        }
        let fills_body = json!({
            "type": "userFillsByTime",
            "user": address,
            "startTime": now_ms - FILLS_LOOKBACK_MS,
            "endTime": now_ms,
            "aggregateByTime": true,
        });
        let filled = http
            .post_json(INFO_URL, &fills_body, WHALE_TIMEOUT)
            .await
            .map_err(|error| error.kind())
            .and_then(|payload| parse_target_fills(&payload, address, &targets));
        match filled {
            Ok(found) => {
                fills.extend(found);
                fill_successful += 1;
            }
            Err(kind) => errors.push(format!("fills:{short}:{kind}")),
        }
    }
    // A notional that overflowed on a hostile answer (|px × sz| beyond f64) would publish as a
    // bare `null` in the sums: name it instead (Python carried the infinity and its store refused
    // the whole publish).
    for (kind, asset, address, notional) in positions
        .iter()
        .map(|p| ("position", &p.asset, &p.address, p.notional_usd))
        .chain(
            fills
                .iter()
                .map(|f| ("fill", &f.asset, &f.address, f.notional_usd)),
        )
    {
        if !notional.is_finite() {
            let short = address.get(..8).unwrap_or(address);
            errors.push(format!("NON_FINITE:{kind}:{short}:{asset}"));
        }
    }
    let rows = aggregate_registered_positions(
        &mappings,
        &positions,
        &fills,
        fill_successful > 0,
        successful > 0,
    );
    let status = if successful == 0 {
        "UNAVAILABLE"
    } else if successful < accounts.len() || !errors.is_empty() {
        "PARTIAL"
    } else {
        "OBSERVED"
    };
    Ok(json!({
        "schema": STOCK_WHALE_SCHEMA,
        "status": status,
        "as_of": observed,
        "source": SOURCE,
        "source_type": SOURCE_TYPE,
        "rows": rows,
        "registered_symbols": seen,
        "unmapped_symbols": unmapped,
        "unmapped_reasons": unmapped_reasons,
        "attempted_wallets": accounts.len(),
        "successful_wallets": successful,
        "successful_fill_wallets": fill_successful,
        "errors": errors,
        "blank_reason": if successful > 0 {
            Value::Null
        } else {
            json!("대형 공개 계정의 xyz 포지션 조회 실패.")
        },
        "disclaimer": DISCLAIMER,
    }))
}

/// `StockWhalePositionProvider._venue_assets`: the `xyz` dex's listed assets, or why not
/// (`meta:<exception>`, `meta:EMPTY_UNIVERSE`).
async fn venue_assets<H: PublicJson>(http: &H) -> (Option<BTreeSet<String>>, Option<String>) {
    let body = json!({"type": "meta", "dex": "xyz"});
    match http.post_json(INFO_URL, &body, WHALE_TIMEOUT).await {
        Err(error) => (None, Some(format!("meta:{}", error.kind()))),
        Ok(payload) => {
            let assets = parse_venue_assets(&payload);
            if assets.is_empty() {
                (None, Some("meta:EMPTY_UNIVERSE".to_owned()))
            } else {
                (Some(assets), None)
            }
        }
    }
}

/// `parse_venue_assets`: the names of a `meta` answer's universe (a mapping's `universe`; in a
/// list, the first item's list `universe`, else the list itself), each also as `xyz:<name>` when
/// it carries no dex prefix.
fn parse_venue_assets(payload: &Value) -> BTreeSet<String> {
    let universe = match payload {
        Value::Object(payload) => payload.get("universe").and_then(Value::as_array),
        Value::Array(items) => Some(
            items
                .iter()
                .find_map(|item| {
                    item.as_object()
                        .and_then(|item| item.get("universe"))
                        .and_then(Value::as_array)
                })
                .unwrap_or(items),
        ),
        _ => None,
    };
    let mut names = BTreeSet::new();
    for item in universe.into_iter().flatten() {
        let raw = match item {
            Value::Object(item) => item.get("name"),
            other => Some(other),
        };
        let text = py_strip(&str_or_empty(raw)).to_owned();
        if text.is_empty() {
            continue;
        }
        if !text.contains(':') {
            names.insert(format!("xyz:{text}"));
        }
        names.insert(text);
    }
    names
}

/// `_US_SYMBOL.fullmatch`: `[A-Z][A-Z0-9]{0,9}`.
fn is_us_symbol(symbol: &str) -> bool {
    let bytes = symbol.as_bytes();
    (1..=10).contains(&bytes.len())
        && bytes[0].is_ascii_uppercase()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// `stock_asset_mapping` of a normalized symbol: the KR table, or a US ticker the venue lists
/// (as `xyz:<ticker>` or bare); never one without the venue's universe.
fn stock_asset_mapping(
    symbol: &str,
    name: Option<String>,
    available: Option<&BTreeSet<String>>,
) -> Option<Mapping> {
    if let Some((_, display, asset)) = KR_HIP3.iter().find(|(code, _, _)| *code == symbol) {
        return Some(Mapping {
            symbol: symbol.to_owned(),
            name: name.unwrap_or_else(|| String::from(*display)),
            asset: String::from(*asset),
        });
    }
    let available = available?;
    if !is_us_symbol(symbol) {
        return None;
    }
    let asset = format!("xyz:{symbol}");
    if available.contains(&asset) || available.contains(symbol) {
        Some(Mapping {
            symbol: symbol.to_owned(),
            name: name.unwrap_or_else(|| symbol.to_owned()),
            asset,
        })
    } else {
        None
    }
}

/// `0x` and 40 lowercase hex digits (`re.fullmatch(r"0x[0-9a-f]{40}", address)`).
fn is_eth_address(address: &str) -> bool {
    address.len() == 42
        && address.starts_with("0x")
        && address.as_bytes()[2..]
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
}

/// `select_large_accounts(limit=24, min_account_value=250_000.0)`: the addresses worth at least
/// the floor, largest first (ties by address), no deduplication; `ValueError` when
/// `leaderboardRows` is not a list.
fn select_large_accounts(payload: &Value) -> Result<Vec<String>, &'static str> {
    let rows = payload
        .get("leaderboardRows")
        .and_then(Value::as_array)
        .ok_or("ValueError")?;
    let mut candidates: Vec<(f64, String)> = Vec::new();
    for row in rows {
        let Value::Object(row) = row else {
            continue;
        };
        let address = py_strip(&str_or_empty(row.get("ethAddress"))).to_lowercase();
        let Some(value) = number(row.get("accountValue")) else {
            continue;
        };
        if is_eth_address(&address) && value >= MIN_ACCOUNT_VALUE {
            candidates.push((value, address));
        }
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    candidates.truncate(MAX_ACCOUNTS);
    Ok(candidates.into_iter().map(|(_, address)| address).collect())
}

/// `parse_target_positions`: the non-zero positions of a target asset with a notional;
/// `ValueError` when `assetPositions` is not a list.
fn parse_target_positions(
    payload: &Value,
    address: &str,
    targets: &BTreeSet<&str>,
) -> Result<Vec<Position>, &'static str> {
    let rows = payload
        .get("assetPositions")
        .and_then(Value::as_array)
        .ok_or("ValueError")?;
    let mut output = Vec::new();
    for wrapper in rows {
        let Some(position) = wrapper.get("position").and_then(Value::as_object) else {
            continue;
        };
        let asset = py_strip(&str_or_empty(position.get("coin"))).to_owned();
        let size = number(position.get("szi")).filter(|size| *size != 0.0);
        let notional = number(position.get("positionValue"));
        if !targets.contains(asset.as_str()) {
            continue;
        }
        let (Some(size), Some(notional)) = (size, notional) else {
            continue;
        };
        let leverage = position
            .get("leverage")
            .and_then(Value::as_object)
            .and_then(|leverage| number(leverage.get("value")));
        output.push(Position {
            address: address.to_owned(),
            asset,
            long: size > 0.0,
            notional_usd: notional.abs(),
            entry_price: number(position.get("entryPx")),
            mark_price: number(position.get("markPx")),
            unrealized_pnl: number(position.get("unrealizedPnl")),
            liquidation_price: number(position.get("liquidationPx")),
            leverage,
        });
    }
    Ok(output)
}

/// `parse_target_fills`: the fills of a target asset with a price, a size and a time;
/// `ValueError` when the answer is not a list.
fn parse_target_fills(
    payload: &Value,
    address: &str,
    targets: &BTreeSet<&str>,
) -> Result<Vec<Fill>, &'static str> {
    let items = payload.as_array().ok_or("ValueError")?;
    let mut output = Vec::new();
    for fill in items {
        let Value::Object(fill) = fill else {
            continue;
        };
        let asset = py_strip(&str_or_empty(fill.get("coin"))).to_owned();
        let price = number(fill.get("px"));
        let size = number(fill.get("sz"));
        let at_ms = number(fill.get("time"));
        if !targets.contains(asset.as_str()) {
            continue;
        }
        let (Some(price), Some(size), Some(at_ms)) = (price, size, at_ms) else {
            continue;
        };
        let raw_side = str_or_empty(fill.get("side")).to_uppercase();
        let side = match raw_side.as_str() {
            "B" => "BUY".to_owned(),
            "A" => "SELL".to_owned(),
            other => other.to_owned(),
        };
        // `int(at_ms)`: truncation toward zero of a finite float.
        #[allow(clippy::cast_possible_truncation)]
        let time_ms = at_ms as i64;
        output.push(Fill {
            address: address.to_owned(),
            asset,
            side,
            direction: str_or_empty(fill.get("dir")),
            price,
            size: size.abs(),
            notional_usd: (price * size).abs(),
            time_ms,
            closed_pnl: number(fill.get("closedPnl")),
            crossed: truthy_opt(fill.get("crossed")),
        });
    }
    Ok(output)
}

/// `aggregate_registered_positions` with the empty one-shot baseline (module doc): per mapping,
/// the long and short books, the three largest positions, the recent fills (newest first, eight
/// kept); an axis not observed is `null` with its reason, never `0`.
fn aggregate_registered_positions(
    mappings: &[Mapping],
    positions: &[Position],
    fills: &[Fill],
    fills_observed: bool,
    positions_observed: bool,
) -> Vec<Value> {
    mappings
        .iter()
        .map(|mapping| {
            let selected: Vec<&Position> = positions
                .iter()
                .filter(|position| position.asset == mapping.asset)
                .collect();
            let wallets = |long: Option<bool>| {
                selected
                    .iter()
                    .filter(|position| long.is_none_or(|long| position.long == long))
                    .map(|position| position.address.as_str())
                    .collect::<BTreeSet<_>>()
                    .len()
            };
            let long_notional = PySum::of(
                selected
                    .iter()
                    .filter(|position| position.long)
                    .map(|position| position.notional_usd),
            );
            let short_notional = PySum::of(
                selected
                    .iter()
                    .filter(|position| !position.long)
                    .map(|position| position.notional_usd),
            );
            let total = long_notional.as_f64() + short_notional.as_f64();
            let mut top = selected.clone();
            top.sort_by(|a, b| b.notional_usd.total_cmp(&a.notional_usd));
            top.truncate(3);
            let mut asset_fills: Vec<&Fill> = fills
                .iter()
                .filter(|fill| fill.asset == mapping.asset)
                .collect();
            asset_fills.sort_by_key(|fill| std::cmp::Reverse(fill.time_ms));
            let side_sum = |side: &str| {
                PySum::of(
                    asset_fills
                        .iter()
                        .filter(|fill| fill.side == side)
                        .map(|fill| fill.notional_usd),
                )
            };
            let buys = side_sum("BUY");
            let sells = side_sum("SELL");
            let trade_wallets = asset_fills
                .iter()
                .map(|fill| fill.address.as_str())
                .collect::<BTreeSet<_>>()
                .len();
            let if_fills = |value: Value| if fills_observed { value } else { Value::Null };
            json!({
                "symbol": mapping.symbol,
                "name": mapping.name,
                "linked_asset": mapping.asset,
                "wallet_count": wallets(None),
                "long_wallets": wallets(Some(true)),
                "short_wallets": wallets(Some(false)),
                "long_notional_usd": long_notional.value(),
                "short_notional_usd": short_notional.value(),
                "net_notional_usd": long_notional.minus(short_notional).value(),
                "delta_net_notional_usd": null,
                "notional_long_ratio": if total > 0.0 {
                    float_value(Some(long_notional.as_f64() / total))
                } else {
                    Value::Null
                },
                "top_positions": top.iter().map(|position| position.to_value()).collect::<Vec<_>>(),
                "recent_trade_count": if_fills(json!(asset_fills.len())),
                "recent_trade_wallets": if_fills(json!(trade_wallets)),
                "recent_buy_notional_usd": if_fills(buys.value()),
                "recent_sell_notional_usd": if_fills(sells.value()),
                "recent_net_trade_usd": if_fills(buys.minus(sells).value()),
                "recent_trades": asset_fills.iter().take(8).map(|fill| fill.to_value()).collect::<Vec<_>>(),
                "recent_blank_reason": if fills_observed {
                    Value::Null
                } else {
                    json!("체결 조회 전건 실패(관측 불가).")
                },
                "position_blank_reason": if positions_observed {
                    Value::Null
                } else {
                    json!("포지션 조회 전건 실패(관측 불가).")
                },
            })
        })
        .collect()
}

// ── the US watchlist read (`watchlist.read_us_watchlist_symbols`, `WatchlistCurationStore`) ──────

/// The store's file name (`paths.WATCHLIST_STATE_FILENAME`).
const WATCHLIST_FILENAME: &str = "watchlist.json";
/// `WatchlistRegistrationProvenance`'s fields.
const PROVENANCE_FIELDS: [&str; 14] = [
    "source_context",
    "symbol",
    "market",
    "candidate_id",
    "scan_run_id",
    "bar_revision",
    "feature_revision",
    "workspace_id",
    "analysis_id",
    "analysis_revision",
    "evidence_set_id",
    "scenario_id",
    "scenario_revision",
    "position_id",
];
/// `contracts.watchlist._CONTEXTS`, sorted.
const PROVENANCE_CONTEXTS: [&str; 6] = [
    "AUTO",
    "AUTO_SCAN",
    "COMPANY_ANALYSIS",
    "DISCOVER",
    "POSITIONS",
    "WATCHLIST",
];
/// `WATCHLIST_CLASSIFICATION_MAX_LEN` = `WATCHLIST_ACTION_STATE_MAX_LEN`.
const LABEL_MAX_CHARS: usize = 64;
/// `WatchlistRecord`'s `user_note` cap.
const NOTE_MAX_CHARS: usize = 1_000;

/// `read_us_watchlist_symbols` over the US state root: the active symbols in the file's record
/// order (no file = none, the `NOT_PRESENT` note Python never shows), or the `UNREADABLE: …`
/// note of a file the store refuses.
fn read_us_watchlist_symbols(us_state_dir: &Path) -> Result<Vec<String>, String> {
    let path = us_state_dir.join(WATCHLIST_FILENAME);
    if !path.exists() {
        return Ok(Vec::new());
    }
    load_watchlist(&path)
        .map_err(|why| format!("UNREADABLE: WatchlistStoreError: {}", py_clip(&why, 120)))
}

/// `WatchlistCurationStore.load` → `active_symbols`: the `WatchlistStoreError` text on refusal.
fn load_watchlist(path: &Path) -> Result<Vec<String>, String> {
    let shown = path.display().to_string();
    let bytes = std::fs::read(path)
        .map_err(|error| format!("watchlist file could not be read ({shown}): {error}"))?;
    let not_json = |why: String| format!("watchlist file is not valid JSON ({shown}): {why}");
    let text =
        std::str::from_utf8(&bytes).map_err(|error| not_json(utf8_error_text(&bytes, error)))?;
    if let Some(why) = json_head_error(text) {
        return Err(not_json(why));
    }
    let data: Value = serde_json::from_str(text).map_err(|error| not_json(error.to_string()))?;
    let data = match data {
        // `read_json_or_none` → `None`: no records.
        Value::Null => return Ok(Vec::new()),
        Value::Object(data) => data,
        _ => return Err(format!("watchlist file is not a JSON object: {shown}")),
    };
    let version = data.get("version").unwrap_or(&Value::Null);
    if !py_eq(version, &json!(1)) {
        return Err(format!(
            "watchlist schema version {} != expected 1 ({shown}) — refusing to load an \
             unrecognized watchlist file",
            py_repr(version)
        ));
    }
    let Some(Value::Object(records)) = data.get("records") else {
        return Err(format!("watchlist 'records' is not an object: {shown}"));
    };
    let mut active = Vec::new();
    for (key, row) in records {
        let (symbol, is_active) = watchlist_record(row)?;
        if symbol != *key {
            return Err(format!(
                "watchlist key {} != record symbol {} (corrupt store)",
                py_str_repr(key),
                py_str_repr(&symbol)
            ));
        }
        if is_active {
            active.push(key.clone());
        }
    }
    Ok(active)
}

/// The `UnicodeDecodeError` text of Python's strict UTF-8 read of the whole file.
fn utf8_error_text(bytes: &[u8], error: std::str::Utf8Error) -> String {
    let start = error.valid_up_to();
    let lead = bytes.get(start).copied().unwrap_or(0);
    let (count, reason) = match error.error_len() {
        None => (bytes.len() - start, "unexpected end of data"),
        Some(len) if !(0xc2..=0xf4).contains(&lead) => (len, "invalid start byte"),
        Some(len) => (len, "invalid continuation byte"),
    };
    if count == 1 {
        format!("'utf-8' codec can't decode byte 0x{lead:02x} in position {start}: {reason}")
    } else {
        format!(
            "'utf-8' codec can't decode bytes in position {start}-{}: {reason}",
            start + count - 1
        )
    }
}

/// The two `JSONDecodeError`s Python names before parsing anything: a byte-order mark, and a text
/// holding no value at all (read with universal newlines). Other damage is `None` (the parser's
/// own text follows — not Python's).
fn json_head_error(text: &str) -> Option<String> {
    if text.starts_with('\u{feff}') {
        return Some(
            "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)".to_owned(),
        );
    }
    let translated = text.replace("\r\n", "\n").replace('\r', "\n");
    if !translated
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\n'))
    {
        return None;
    }
    let position = translated.len();
    let line = translated.matches('\n').count() + 1;
    let column = translated
        .rfind('\n')
        .map_or(position + 1, |newline| position - newline);
    Some(format!(
        "Expecting value: line {line} column {column} (char {position})"
    ))
}

/// `WatchlistRecord.from_dict` (with `__post_init__`): the record's symbol and whether it is
/// active, or the `WatchlistStoreError` text.
fn watchlist_record(data: &Value) -> Result<(String, bool), String> {
    let Value::Object(map) = data else {
        return Err(format!(
            "watchlist record is not an object: {}",
            py_repr(data)
        ));
    };
    let corrupt = |why: String| {
        let symbol = map.get("symbol").map_or_else(|| "None".to_owned(), py_repr);
        format!("corrupt watchlist record {symbol}: {why}")
    };
    let text_unless_none = |key: &str| map.get(key).filter(|value| !value.is_null()).map(py_str);
    let required = |key: &str| map.get(key).ok_or_else(|| corrupt(py_str_repr(key)));
    let mut classification = text_unless_none("classification");
    let mut action_state = text_unless_none("action_state");
    // The v1 migration of an action stored as a classification.
    let migrated = match classification.as_deref() {
        Some("short_term_watch") => Some("setup_wait"),
        Some("reentry_watch") => Some("reentry_wait"),
        _ => None,
    };
    if let Some(action) = migrated {
        classification = None;
        if action_state.as_deref().is_none_or(str::is_empty) {
            action_state = Some(action.to_owned());
        }
    }
    // The constructor's arguments, in Python's evaluation order.
    let symbol = py_str(required("symbol")?);
    let registered_at = py_str(required("registered_at")?);
    let registration_source = py_str(required("registration_source")?);
    let last_seen = py_str(required("last_seen")?);
    let active = truthy(required("active")?);
    if let Some(price) = map.get("capture_price").filter(|value| !value.is_null()) {
        python_float(price).map_err(&corrupt)?;
    }
    let removed_at = text_unless_none("removed_at");
    let user_note = text_unless_none("user_note");
    let owner = map
        .get("registration_provenance")
        .filter(|value| !value.is_null())
        .map(|raw| provenance_symbol(raw).map_err(&corrupt))
        .transpose()?;
    // `__post_init__`.
    if symbol.is_empty() {
        return Err("symbol required".to_owned());
    }
    if !matches!(registration_source.as_str(), "auto" | "manual") {
        return Err(format!(
            "{symbol}: registration_source must be one of ('auto', 'manual'), got {}",
            py_str_repr(&registration_source)
        ));
    }
    require_date(&registered_at, "registered_at")?;
    require_date(&last_seen, "last_seen")?;
    if let Some(removed) = removed_at.as_deref().filter(|removed| !removed.is_empty()) {
        require_date(removed, "removed_at")?;
    }
    if !active && removed_at.is_none() {
        return Err(format!("{symbol}: inactive record must have removed_at"));
    }
    if active && removed_at.is_some() {
        return Err(format!("{symbol}: active record must not have removed_at"));
    }
    if user_note
        .as_ref()
        .is_some_and(|note| note.chars().count() > NOTE_MAX_CHARS)
    {
        return Err(format!(
            "{symbol}: user_note exceeds {NOTE_MAX_CHARS} characters"
        ));
    }
    if classification
        .as_ref()
        .is_some_and(|label| label.chars().count() > LABEL_MAX_CHARS)
    {
        return Err(format!(
            "{symbol}: classification exceeds {LABEL_MAX_CHARS} characters"
        ));
    }
    if action_state
        .as_ref()
        .is_some_and(|label| label.chars().count() > LABEL_MAX_CHARS)
    {
        return Err(format!(
            "{symbol}: action_state exceeds {LABEL_MAX_CHARS} characters"
        ));
    }
    if owner.is_some_and(|owner| owner != symbol) {
        return Err(format!(
            "{symbol}: registration provenance symbol must match record"
        ));
    }
    Ok((symbol, active))
}

/// Python `float(value)` accepting the value, or the exception text (`ValueError` of a string,
/// `TypeError` of a container).
fn python_float(value: &Value) -> Result<(), String> {
    match value {
        Value::Array(_) => {
            Err("float() argument must be a string or a real number, not 'list'".to_owned())
        }
        Value::Object(_) => {
            Err("float() argument must be a string or a real number, not 'dict'".to_owned())
        }
        Value::String(text) if float_py(Some(value)).is_none() => Err(format!(
            "could not convert string to float: {}",
            py_str_repr(text)
        )),
        _ => Ok(()),
    }
}

/// `WatchlistRegistrationProvenance.from_dict`: its `symbol`, or the
/// `WatchlistProvenanceError` text.
fn provenance_symbol(raw: &Value) -> Result<String, String> {
    let Value::Object(raw) = raw else {
        return Err("registration provenance must be an object".to_owned());
    };
    let mut unknown: Vec<&String> = raw
        .keys()
        .filter(|key| !PROVENANCE_FIELDS.contains(&key.as_str()))
        .collect();
    unknown.sort();
    if !unknown.is_empty() {
        let names: Vec<String> = unknown.iter().map(|key| py_str_repr(key)).collect();
        return Err(format!(
            "registration provenance has unknown fields: [{}]",
            names.join(", ")
        ));
    }
    let field = |name: &str| raw.get(name).unwrap_or(&Value::Null);
    let filled = |value: &Value| {
        value
            .as_str()
            .is_some_and(|text| !py_strip(text).is_empty())
    };
    let context = field("source_context");
    match context {
        Value::Array(_) => {
            return Err("invalid registration provenance: unhashable type: 'list'".to_owned());
        }
        Value::Object(_) => {
            return Err("invalid registration provenance: unhashable type: 'dict'".to_owned());
        }
        _ => {}
    }
    if !context
        .as_str()
        .is_some_and(|context| PROVENANCE_CONTEXTS.contains(&context))
    {
        let names: Vec<String> = PROVENANCE_CONTEXTS
            .iter()
            .map(|name| py_str_repr(name))
            .collect();
        return Err(format!(
            "source_context must be one of [{}], got {}",
            names.join(", "),
            py_repr(context)
        ));
    }
    for name in ["symbol", "market"] {
        if !filled(field(name)) {
            return Err(format!("{name} must be a non-empty string"));
        }
    }
    let groups: [(&[&str], &str); 3] = [
        (
            &["candidate_id", "scan_run_id", "bar_revision"],
            "candidate identity requires candidate_id, scan_run_id, and bar_revision",
        ),
        (
            &["analysis_id", "analysis_revision", "evidence_set_id"],
            "analysis identity requires analysis_id, analysis_revision, and evidence_set_id",
        ),
        (
            &["scenario_id", "scenario_revision"],
            "scenario identity requires scenario_id and scenario_revision",
        ),
    ];
    for (names, why) in groups {
        let any_set = names.iter().any(|name| !field(name).is_null());
        if any_set && !names.iter().all(|name| filled(field(name))) {
            return Err(why.to_owned());
        }
    }
    for name in ["feature_revision", "workspace_id", "position_id"] {
        if !field(name).is_null() && !filled(field(name)) {
            return Err(format!("{name} must be a non-empty string"));
        }
    }
    let owned = ["candidate_id", "analysis_id", "scenario_id", "position_id"]
        .iter()
        .any(|name| truthy(field(name)));
    if !owned {
        return Err("at least one owning identity reference is required".to_owned());
    }
    Ok(py_str(field("symbol")))
}

/// `watchlist._require_date`: `date.fromisoformat(value)` accepts it, or the error text.
fn require_date(value: &str, name: &str) -> Result<(), String> {
    if py_date_fromisoformat(value) {
        Ok(())
    } else {
        Err(format!(
            "{name} must be an ISO date, got {}",
            py_str_repr(value)
        ))
    }
}

/// Whether CPython 3.12's `date.fromisoformat` accepts `text` (`_datetimemodule.c`
/// `date_fromisoformat` / `parse_isoformat_date`): 7, 8 or 10 UTF-8 bytes; four year digits; an
/// optional `-`; then `Www[-]D` / `Www` (an ISO week date) or `MM[-]DD`; the date valid in years
/// 1–9999. Like CPython, bytes after the parsed date are not looked at (`2026080912` is
/// `2026-08-09`).
fn py_date_fromisoformat(text: &str) -> bool {
    let bytes = text.as_bytes();
    if !matches!(bytes.len(), 7 | 8 | 10) {
        return false;
    }
    // The C string's NUL terminator past the end: never a digit, `-` or `W`.
    let at = |index: usize| bytes.get(index).copied().unwrap_or(0);
    let digits = |start: usize, count: usize| -> Option<u32> {
        (start..start + count).try_fold(0_u32, |value, index| {
            let digit = at(index).wrapping_sub(b'0');
            if digit <= 9 {
                Some(value * 10 + u32::from(digit))
            } else {
                None
            }
        })
    };
    let Some(year) = digits(0, 4) else {
        return false;
    };
    let Ok(year) = i32::try_from(year) else {
        return false;
    };
    let mut cursor = 4;
    let separated = at(cursor) == b'-';
    if separated {
        cursor += 1;
    }
    if at(cursor) == b'W' {
        cursor += 1;
        let Some(week) = digits(cursor, 2) else {
            return false;
        };
        cursor += 2;
        let day = if cursor < bytes.len() {
            if separated && at(cursor) != b'-' {
                return false;
            }
            if separated {
                cursor += 1;
            }
            match digits(cursor, 1) {
                Some(day) => day,
                None => return false,
            }
        } else {
            1
        };
        let weekday = match day {
            1 => Weekday::Mon,
            2 => Weekday::Tue,
            3 => Weekday::Wed,
            4 => Weekday::Thu,
            5 => Weekday::Fri,
            6 => Weekday::Sat,
            7 => Weekday::Sun,
            _ => return false,
        };
        return (1..=9999).contains(&year)
            && NaiveDate::from_isoywd_opt(year, week, weekday)
                .is_some_and(|date| (1..=9999).contains(&date.year()));
    }
    let Some(month) = digits(cursor, 2) else {
        return false;
    };
    cursor += 2;
    if separated && at(cursor) != b'-' {
        return false;
    }
    if separated {
        cursor += 1;
    }
    let Some(day) = digits(cursor, 2) else {
        return false;
    };
    (1..=9999).contains(&year) && NaiveDate::from_ymd_opt(year, month, day).is_some()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::super::testing::{FakeHttp, assert_json_eq, context};
    use super::*;

    /// The harness's fixed instant (`datetime.now(UTC)` and `time.time()` patched to it).
    const NOW: &str = "2026-10-14T00:00:30+00:00";
    /// `int((time.time() - 6 * 3600) * 1000)` and `int(time.time() * 1000)` at [`NOW`].
    const START_MS: i64 = 1_791_914_430_000;
    const END_MS: i64 = 1_791_936_030_000;

    /// A harness value, pasted as the Python printed it (`json.dumps`).
    fn python(text: &str) -> Value {
        serde_json::from_str(text).expect("a pasted Python value")
    }

    fn addr(digit: char) -> String {
        format!("0x{}", digit.to_string().repeat(40))
    }

    fn meta() -> Value {
        json!({"type": "meta", "dex": "xyz"})
    }

    fn state(user: &str) -> Value {
        json!({"type": "clearinghouseState", "user": user, "dex": "xyz"})
    }

    fn fills(user: &str) -> Value {
        json!({"type": "userFillsByTime", "user": user, "startTime": START_MS,
               "endTime": END_MS, "aggregateByTime": true})
    }

    fn post(http: &mut FakeHttp, body: Value, answer: Result<Value, &'static str>) {
        http.posts
            .insert((INFO_URL.to_owned(), body.to_string()), answer);
    }

    fn universe() -> Value {
        json!({"universe": [{"name": "xyz:SMSN", "szDecimals": 3}, {"name": "SKHX"},
                            {"name": "xyz:NVDA"}, {"name": ""}, {"name": null}]})
    }

    /// The harness's `STATE_B`: two target positions (one short, a string leverage), a
    /// non-target coin, a zero size and a broken wrapper.
    fn state_b() -> Value {
        json!({"marginSummary": {"accountValue": "1200000.5"}, "assetPositions": [
            {"type": "oneWay", "position": {"coin": "xyz:SMSN", "szi": "2",
                "positionValue": "1000.5", "entryPx": "480", "markPx": "500.25",
                "unrealizedPnl": "40.5", "liquidationPx": null,
                "leverage": {"type": "cross", "value": 3}}},
            {"type": "oneWay", "position": {"coin": "xyz:SKHX", "szi": "-1.5",
                "positionValue": "-750", "entryPx": "520.1", "markPx": "500",
                "unrealizedPnl": "-30.15", "liquidationPx": "900.5",
                "leverage": {"type": "isolated", "value": "5"}}},
            {"type": "oneWay", "position": {"coin": "BTC", "szi": "3", "positionValue": "3000"}},
            {"type": "oneWay", "position": {"coin": "xyz:NVDA", "szi": "0", "positionValue": "0"}},
            {"type": "oneWay", "position": "broken"},
        ]})
    }

    /// The harness's `FILLS_B`: buy/sell codes, a lowercase and an unknown side, a text time, a
    /// non-target coin and a fill without a price.
    fn fills_b() -> Value {
        json!([
            {"coin": "xyz:SMSN", "side": "B", "dir": "Open Long", "px": "500", "sz": "2",
             "time": 1_760_400_000_000_i64, "closedPnl": "0.0", "crossed": true, "hash": "0x01"},
            {"coin": "xyz:SMSN", "side": "A", "dir": "Close Long", "px": "510.5", "sz": "1",
             "time": 1_760_400_005_000_i64, "closedPnl": "10.5", "crossed": false},
            {"coin": "BTC", "side": "B", "dir": "Open Long", "px": "60000", "sz": "1",
             "time": 1_760_400_006_000_i64},
            {"coin": "xyz:SKHX", "side": "x", "dir": null, "px": "200", "sz": "-0.5",
             "time": "1760399990000.0", "crossed": "yes"},
            {"coin": "xyz:SKHX", "side": "a", "dir": "Open Short", "px": "201", "sz": "0.25",
             "time": 1_760_399_990_000_i64},
            {"coin": "xyz:SMSN", "side": "B", "px": "bad", "sz": "1", "time": 1},
        ])
    }

    async fn run(http: FakeHttp, rows: &[Value]) -> Value {
        let mut ctx = context(http, Err("none".into()), "unused".into(), NOW);
        stock_whale_live(&mut ctx, rows).await
    }

    /// A state directory `<root>/data/state` removed when dropped.
    struct Scratch {
        root: PathBuf,
        state: PathBuf,
    }

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos());
            let root = std::env::temp_dir()
                .join(format!("desk-whale-{tag}-{}-{nanos}", std::process::id()));
            let state = root.join("data").join("state");
            std::fs::create_dir_all(&state).expect("scratch state dir");
            Scratch { root, state }
        }

        /// Writes the US watchlist file; its path.
        fn write_us(&self, bytes: &[u8]) -> PathBuf {
            let dir = self.root.join("data").join("us").join("state");
            std::fs::create_dir_all(&dir).expect("scratch us dir");
            let path = dir.join("watchlist.json");
            std::fs::write(&path, bytes).expect("scratch watchlist");
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn record(symbol: &str) -> Value {
        json!({"symbol": symbol, "registered_at": "2026-08-09", "registration_source": "manual",
               "registration_reason": "operator:desk", "last_seen": "2026-08-09", "active": true,
               "scan_strategy": null, "capture_price": null, "removed_at": null,
               "removal_reason": null, "user_note": null, "classification": null,
               "action_state": null, "registration_provenance": null})
    }

    /// `record` with `changes` laid over it (`dict.update`).
    fn with(mut base: Value, changes: Value) -> Value {
        if let (Some(base), Value::Object(changes)) = (base.as_object_mut(), changes) {
            base.extend(changes);
        }
        base
    }

    fn file(document: Value) -> Vec<u8> {
        serde_json::to_vec(&document).expect("a JSON document")
    }

    /// `_ownership_registration_rows`' error for the store message `template` (`{PATH}` = the
    /// file): `f"US 워치리스트 손상: {note}"[:300]` with `note` = `UNREADABLE: …{str(exc)[:120]}`.
    fn us_error(template: &str, path: &Path) -> String {
        let message = template.replace("{PATH}", &path.display().to_string());
        py_clip(
            &format!(
                "US 워치리스트 손상: UNREADABLE: WatchlistStoreError: {}",
                py_clip(&message, 120)
            ),
            300,
        )
    }

    /// The harness's US file of `registration_valid`.
    fn harness_us_file() -> Vec<u8> {
        file(json!({"version": 1, "records": {
            "NVDA": record("NVDA"),
            "AAPL": with(record("AAPL"), json!({"capture_price": 231.5, "action_state": "setup_wait"})),
            "TD": with(record("TD"), json!({"active": false, "removed_at": "2026-09-25",
                "removal_reason": "policy_migration:scan_shortlist_not_curated",
                "capture_price": 119.29000091552734})),
            "msft": with(record("msft"), json!({"registration_source": "auto",
                "registration_reason": "us_scan:swing", "classification": "short_term_watch",
                "registration_provenance": {"source_context": "DISCOVER", "symbol": "msft",
                    "market": "US", "candidate_id": "c1", "scan_run_id": "r1",
                    "bar_revision": "b1"}})),
        }}))
    }

    /// The harness's KR rows (`KR_ROWS`).
    fn harness_kr_rows() -> Vec<Value> {
        vec![
            json!({"symbol": "005930", "name": "삼성전자", "market": "KR", "health": "LIVE"}),
            json!({"symbol": " 000660 ", "name": "SK하이닉스"}),
            json!({"symbol": "035720", "name": "카카오"}),
            json!({"symbol": "005930", "name": "중복"}),
            json!({"symbol": ""}),
            json!("not-a-row"),
            json!({"symbol": "005380"}),
            json!({"symbol": "nvda", "market": "us", "name": "엔비디아"}),
        ]
    }

    /// The harness's KR rows and US file (`registration_valid`): KR rows copied with the
    /// normalized symbol and market, duplicates and symbol-less rows dropped, a KR row already
    /// registering `("US", "NVDA")`, then the file's active symbols in sorted order (`msft`
    /// carries a valid provenance and the legacy classification). Missing file: the KR rows and
    /// the KR error alone; a falsy KR error is none.
    #[test]
    fn the_registration_rows_join_the_kr_rows_and_the_us_watchlist_as_python_did() {
        let scratch = Scratch::new("valid");
        scratch.write_us(&harness_us_file());
        let (rows, error) = ownership_registration_rows(&harness_kr_rows(), &scratch.state, None);
        assert_json_eq(
            &json!({"rows": rows, "error": error}),
            &python(
                r#"{"rows": [{"symbol": "005930", "name": "삼성전자", "market": "KR", "health": "LIVE"}, {"symbol": "000660", "name": "SK하이닉스", "market": "KR"}, {"symbol": "035720", "name": "카카오", "market": "KR"}, {"symbol": "005380", "market": "KR"}, {"symbol": "NVDA", "market": "US", "name": "엔비디아"}, {"symbol": "AAPL", "name": "AAPL", "market": "US", "registration_source": "US_WATCHLIST"}, {"symbol": "MSFT", "name": "MSFT", "market": "US", "registration_source": "US_WATCHLIST"}], "error": null}"#,
            ),
        );

        let missing = Scratch::new("missing");
        let (rows, error) = ownership_registration_rows(
            &[json!({"symbol": "005930", "name": "삼성전자"})],
            &missing.state,
            Some(&json!("KR 관심종목 구획 손상")),
        );
        assert_json_eq(
            &json!({"rows": rows, "error": error}),
            &python(
                r#"{"rows": [{"symbol": "005930", "name": "삼성전자", "market": "KR"}], "error": "KR 관심종목 구획 손상"}"#,
            ),
        );
        let (rows, error) = ownership_registration_rows(&[], &missing.state, Some(&json!(0)));
        assert!(rows.is_empty());
        assert_eq!(error, None);
    }

    /// Every store refusal of the harness (`damaged_*`): the rows stay the KR rows and the error
    /// is the Python sentence (`message`, the path put back); the accepted shapes (`version`
    /// `1.0` / `true`, `active: "false"` truthy, a JSON `null` file, numeric dates, an ISO week
    /// date, CRLF) add their active symbols without an error.
    #[test]
    fn a_damaged_us_watchlist_is_the_python_error_sentence() {
        let kr = [json!({"symbol": "005930", "name": "삼성전자"})];
        let kr_only = json!([{"symbol": "005930", "name": "삼성전자", "market": "KR"}]);
        let with_nvda = json!([{"symbol": "005930", "name": "삼성전자", "market": "KR"},
            {"symbol": "NVDA", "name": "NVDA", "market": "US", "registration_source": "US_WATCHLIST"}]);
        let records = |records: Value| file(json!({"version": 1, "records": records}));
        let nvda = |changes: Value| records(json!({"NVDA": with(record("NVDA"), changes)}));
        let provenance = |provenance: Value| nvda(json!({"registration_provenance": provenance}));
        let mut missing_last_seen = record("NVDA");
        if let Some(map) = missing_last_seen.as_object_mut() {
            map.remove("last_seen");
        }
        let refused: Vec<(&str, Vec<u8>, &str)> = vec![
            (
                "records_list",
                file(json!({"version": 1, "records": []})),
                "watchlist 'records' is not an object: {PATH}",
            ),
            (
                "version_text",
                file(json!({"version": "1", "records": {}})),
                "watchlist schema version '1' != expected 1 ({PATH}) — refusing to load an unrecognized watchlist file",
            ),
            (
                "not_object",
                file(json!([1, 2])),
                "watchlist file is not a JSON object: {PATH}",
            ),
            (
                "missing_last_seen",
                records(json!({"NVDA": missing_last_seen})),
                "corrupt watchlist record 'NVDA': 'last_seen'",
            ),
            (
                "inactive_no_removed",
                records(json!({"TD": with(record("TD"), json!({"active": false}))})),
                "TD: inactive record must have removed_at",
            ),
            (
                "key_mismatch",
                records(json!({"NVDA": record("AMD")})),
                "watchlist key 'NVDA' != record symbol 'AMD' (corrupt store)",
            ),
            (
                "provenance_unknown",
                provenance(json!({"source_context": "DISCOVER", "symbol": "NVDA",
                "market": "US", "foo": 1, "bar": 2})),
                "corrupt watchlist record 'NVDA': registration provenance has unknown fields: ['bar', 'foo']",
            ),
            (
                "provenance_context",
                provenance(json!({"source_context": "X", "symbol": "NVDA",
                "market": "US", "position_id": "p"})),
                "corrupt watchlist record 'NVDA': source_context must be one of ['AUTO', 'AUTO_SCAN', 'COMPANY_ANALYSIS', 'DISCOVER', 'POSITIONS', 'WATCHLIST'], got 'X'",
            ),
            (
                "provenance_unhashable",
                provenance(json!({"source_context": ["DISCOVER"],
                "symbol": "NVDA", "market": "US"})),
                "corrupt watchlist record 'NVDA': invalid registration provenance: unhashable type: 'list'",
            ),
            (
                "provenance_group",
                provenance(json!({"source_context": "AUTO", "symbol": "NVDA",
                "market": "US", "candidate_id": "c", "scan_run_id": " "})),
                "corrupt watchlist record 'NVDA': candidate identity requires candidate_id, scan_run_id, and bar_revision",
            ),
            (
                "provenance_none",
                provenance(json!({"source_context": "AUTO", "symbol": "NVDA",
                "market": "US"})),
                "corrupt watchlist record 'NVDA': at least one owning identity reference is required",
            ),
            (
                "provenance_symbol",
                provenance(json!({"source_context": "AUTO", "symbol": "AMD",
                "market": "US", "position_id": "p"})),
                "NVDA: registration provenance symbol must match record",
            ),
            (
                "provenance_not_object",
                provenance(json!("x")),
                "corrupt watchlist record 'NVDA': registration provenance must be an object",
            ),
            (
                "capture_text",
                nvda(json!({"capture_price": "abc"})),
                "corrupt watchlist record 'NVDA': could not convert string to float: 'abc'",
            ),
            (
                "capture_list",
                nvda(json!({"capture_price": [1]})),
                "corrupt watchlist record 'NVDA': float() argument must be a string or a real number, not 'list'",
            ),
            (
                "bad_date",
                nvda(json!({"registered_at": "2026-13-01"})),
                "registered_at must be an ISO date, got '2026-13-01'",
            ),
            (
                "null_date",
                nvda(json!({"last_seen": null})),
                "last_seen must be an ISO date, got 'None'",
            ),
            (
                "active_removed",
                nvda(json!({"removed_at": "2026-09-25"})),
                "NVDA: active record must not have removed_at",
            ),
            (
                "empty_removed_active",
                nvda(json!({"removed_at": ""})),
                "NVDA: active record must not have removed_at",
            ),
            (
                "source",
                nvda(json!({"registration_source": "bulk"})),
                "NVDA: registration_source must be one of ('auto', 'manual'), got 'bulk'",
            ),
            (
                "note_long",
                nvda(json!({"user_note": "가".repeat(1001)})),
                "NVDA: user_note exceeds 1000 characters",
            ),
            (
                "class_long",
                nvda(json!({"classification": "c".repeat(65)})),
                "NVDA: classification exceeds 64 characters",
            ),
            (
                "action_long",
                nvda(json!({"action_state": "a".repeat(65)})),
                "NVDA: action_state exceeds 64 characters",
            ),
            (
                "record_not_object",
                records(json!({"NVDA": ["NVDA", 1.5, null, true]})),
                "watchlist record is not an object: ['NVDA', 1.5, None, True]",
            ),
            (
                "symbol_empty",
                records(json!({"": record("")})),
                "symbol required",
            ),
            (
                "empty_file",
                Vec::new(),
                "watchlist file is not valid JSON ({PATH}): Expecting value: line 1 column 1 (char 0)",
            ),
            (
                "blank_file",
                b" \r\n\t\r".to_vec(),
                "watchlist file is not valid JSON ({PATH}): Expecting value: line 3 column 1 (char 4)",
            ),
            (
                "bom_file",
                b"\xef\xbb\xbf{}".to_vec(),
                "watchlist file is not valid JSON ({PATH}): Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
            ),
            (
                "utf8_start",
                b"{\"version\": 1, \"records\": {\"\xff\": 1}}".to_vec(),
                "watchlist file is not valid JSON ({PATH}): 'utf-8' codec can't decode byte 0xff in position 28: invalid start byte",
            ),
            (
                "utf8_continuation",
                b"{\"version\": 1, \"records\": {\"\xea\x41\": 1}}".to_vec(),
                "watchlist file is not valid JSON ({PATH}): 'utf-8' codec can't decode byte 0xea in position 28: invalid continuation byte",
            ),
            (
                "utf8_end",
                b"{\"version\": 1, \"records\": {\"\xea\xb0".to_vec(),
                "watchlist file is not valid JSON ({PATH}): 'utf-8' codec can't decode bytes in position 28-29: unexpected end of data",
            ),
        ];
        for (tag, bytes, template) in refused {
            let scratch = Scratch::new(tag);
            let path = scratch.write_us(&bytes);
            let (rows, error) = ownership_registration_rows(&kr, &scratch.state, None);
            assert_json_eq(&json!(rows), &kr_only);
            assert_eq!(error, Some(us_error(template, &path)), "{tag}");
        }
        let accepted: Vec<(&str, Vec<u8>, &Value)> = vec![
            (
                "version_float",
                file(json!({"version": 1.0, "records": {"NVDA": record("NVDA")}})),
                &with_nvda,
            ),
            (
                "version_true",
                file(json!({"version": true,
                "records": {"NVDA": with(record("NVDA"), json!({"active": "false"}))}})),
                &with_nvda,
            ),
            ("null_file", b"null".to_vec(), &kr_only),
            (
                "numeric_dates",
                nvda(
                    json!({"registered_at": 20_260_809, "last_seen": 20_260_809.0,
                "capture_price": " 1_000.5 "}),
                ),
                &with_nvda,
            ),
            (
                "week_date",
                nvda(json!({"registered_at": "2026-W53-7"})),
                &with_nvda,
            ),
            (
                "bad_removed",
                records(json!({"TD": with(record("TD"),
                json!({"active": false, "removed_at": 20_260_925}))})),
                &kr_only,
            ),
            (
                "crlf_valid",
                b"{\"version\": 1,\r\n \"records\": {}}\r\n".to_vec(),
                &kr_only,
            ),
        ];
        for (tag, bytes, expected) in accepted {
            let scratch = Scratch::new(tag);
            scratch.write_us(&bytes);
            let (rows, error) = ownership_registration_rows(&kr, &scratch.state, None);
            assert_json_eq(&json!(rows), expected);
            assert_eq!(error, None, "{tag}");
        }
        // The KR error first, both clipped, joined, clipped again (`damaged_with_kr_error`).
        let scratch = Scratch::new("with_kr_error");
        let path = scratch.write_us(&file(json!({"version": 1, "records": []})));
        let kr_error = json!("x".repeat(250));
        let (_, error) = ownership_registration_rows(&kr, &scratch.state, Some(&kr_error));
        let joined = format!(
            "{} | {}",
            "x".repeat(250),
            us_error("watchlist 'records' is not an object: {PATH}", &path)
        );
        assert_eq!(error, Some(py_clip(&joined, 300)));
        // Other JSON damage: the sentence up to the decoder's text (that text is serde_json's,
        // not Python's — `damaged_bad_json` read `Expecting property name enclosed in double
        // quotes: line 1 column 15 (char 14)`).
        let scratch = Scratch::new("bad_json");
        let path = scratch.write_us(b"{\"version\": 1,");
        let (_, error) = ownership_registration_rows(&kr, &scratch.state, None);
        let head = us_error("watchlist file is not valid JSON ({PATH}): ", &path);
        assert!(
            error
                .as_deref()
                .is_some_and(|error| error.starts_with(&head)),
            "{error:?}"
        );
    }

    /// CPython 3.12 `date.fromisoformat` on the harness's table (`date_table`).
    #[test]
    fn date_fromisoformat_accepts_what_python_accepts() {
        let table = python(
            r#"[["2026-08-09", true], ["20260809", true], ["2026-W01", true], ["2026W01", true], ["2026W011", true], ["2026-W01-1", true], ["2026-W53-7", true], ["2025-W53", false], ["2020-W53", true], ["2026-W00", false], ["2026-W01-8", false], ["2026080912", true], ["2026-02-30", false], ["2024-02-29", true], ["0000-01-01", false], ["0001-01-01", true], ["9999-12-31", true], ["9999-W52-5", true], ["9999-W52-6", false], ["2026-08", false], ["2026-8-09", false], ["20260809.0", true], [" 2026-08-09", false], ["2026-08-0a", false], ["2026/08/09", false], ["2026-0809", false], ["202608-09", false], ["2026-08-09T", false], ["20260809é", true], ["2026W01é", false], ["", false], ["None", false], ["2026-W1-1", false], ["2026W01-1", false], ["2026-W011", false]]"#,
        );
        for case in table.as_array().expect("a table") {
            let text = case[0].as_str().expect("a text");
            let accepted = case[1].as_bool().expect("a verdict");
            assert_eq!(py_date_fromisoformat(text), accepted, "{text:?}");
        }
    }

    /// The harness's chained run (`registration_valid` → `whale_partial`): the leaderboard's
    /// three accounts over the floor (case-folded, ties by address), one position read failing
    /// (`ReadTimeout`), one fills answer not a list (`ValueError`) — `PARTIAL`; integer `0` for
    /// empty books, floats otherwise; the calls in Python's order with Python's bodies.
    #[tokio::test]
    async fn the_registered_stocks_whale_positions_as_python_read_them() {
        let scratch = Scratch::new("chain");
        scratch.write_us(&harness_us_file());
        let (registration, error) =
            ownership_registration_rows(&harness_kr_rows(), &scratch.state, None);
        assert_eq!(error, None);

        let (a, b, f) = (addr('a'), addr('b'), addr('f'));
        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(universe()));
        http.answers.insert(
            LEADERBOARD_URL.to_owned(),
            Ok(json!({"leaderboardRows": [
                {"ethAddress": a, "accountValue": "900000", "displayName": null},
                {"ethAddress": format!(" 0X{} ", "B".repeat(40)), "accountValue": 1_200_000.5},
                {"ethAddress": addr('c'), "accountValue": "100000"},
                {"ethAddress": "0x123", "accountValue": "5000000"},
                {"ethAddress": addr('e'), "accountValue": "nan"},
                {"ethAddress": f, "accountValue": "900000.0"},
                {"ethAddress": addr('9'), "accountValue": true},
                "not-a-row",
            ]})),
        );
        post(&mut http, state(&b), Ok(state_b()));
        post(&mut http, fills(&b), Ok(fills_b()));
        post(
            &mut http,
            state(&a),
            Ok(json!({"assetPositions": [
                {"position": {"coin": "xyz:SMSN", "szi": "-3", "positionValue": "1500",
                              "markPx": "500", "leverage": 7}},
                {"position": {"coin": " xyz:NVDA ", "szi": "10", "positionValue": "1800.25",
                              "entryPx": "175.5", "markPx": "180.025", "unrealizedPnl": "45.25",
                              "liquidationPx": "120", "leverage": {"value": "nan"}}},
                {"position": {"coin": "xyz:SMSN", "szi": "1", "positionValue": "1000.5",
                              "markPx": "500"}},
            ]})),
        );
        post(&mut http, fills(&a), Ok(json!({"not": "a list"})));
        post(&mut http, state(&f), Err("ReadTimeout"));
        post(&mut http, fills(&f), Ok(json!([])));
        let calls = http.calls.clone();

        let section = run(http, &registration).await;
        assert_json_eq(
            &section,
            &python(
                r#"{
 "schema": "external_position_consensus.v1",
 "status": "PARTIAL",
 "as_of": "2026-10-14T00:00:30+00:00",
 "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
 "source_type": "HL_HIP3_PERP",
 "rows": [
  {"symbol": "005930", "name": "삼성전자", "linked_asset": "xyz:SMSN", "wallet_count": 2, "long_wallets": 2, "short_wallets": 1, "long_notional_usd": 2001.0, "short_notional_usd": 1500.0, "net_notional_usd": 501.0, "delta_net_notional_usd": null, "notional_long_ratio": 0.5715509854327335, "top_positions": [{"address": "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "asset": "xyz:SMSN", "side": "SHORT", "notional_usd": 1500.0, "entry_price": null, "mark_price": 500.0, "unrealized_pnl": null, "liquidation_price": null, "leverage": null}, {"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SMSN", "side": "LONG", "notional_usd": 1000.5, "entry_price": 480.0, "mark_price": 500.25, "unrealized_pnl": 40.5, "liquidation_price": null, "leverage": 3.0}, {"address": "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "asset": "xyz:SMSN", "side": "LONG", "notional_usd": 1000.5, "entry_price": null, "mark_price": 500.0, "unrealized_pnl": null, "liquidation_price": null, "leverage": null}], "recent_trade_count": 2, "recent_trade_wallets": 1, "recent_buy_notional_usd": 1000.0, "recent_sell_notional_usd": 510.5, "recent_net_trade_usd": 489.5, "recent_trades": [{"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SMSN", "side": "SELL", "direction": "Close Long", "price": 510.5, "size": 1.0, "notional_usd": 510.5, "time_ms": 1760400005000, "closed_pnl": 10.5, "crossed": false}, {"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SMSN", "side": "BUY", "direction": "Open Long", "price": 500.0, "size": 2.0, "notional_usd": 1000.0, "time_ms": 1760400000000, "closed_pnl": 0.0, "crossed": true}], "recent_blank_reason": null, "position_blank_reason": null},
  {"symbol": "000660", "name": "SK하이닉스", "linked_asset": "xyz:SKHX", "wallet_count": 1, "long_wallets": 0, "short_wallets": 1, "long_notional_usd": 0, "short_notional_usd": 750.0, "net_notional_usd": -750.0, "delta_net_notional_usd": null, "notional_long_ratio": 0.0, "top_positions": [{"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SKHX", "side": "SHORT", "notional_usd": 750.0, "entry_price": 520.1, "mark_price": 500.0, "unrealized_pnl": -30.15, "liquidation_price": 900.5, "leverage": 5.0}], "recent_trade_count": 2, "recent_trade_wallets": 1, "recent_buy_notional_usd": 0, "recent_sell_notional_usd": 50.25, "recent_net_trade_usd": -50.25, "recent_trades": [{"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SKHX", "side": "X", "direction": "", "price": 200.0, "size": 0.5, "notional_usd": 100.0, "time_ms": 1760399990000, "closed_pnl": null, "crossed": true}, {"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SKHX", "side": "SELL", "direction": "Open Short", "price": 201.0, "size": 0.25, "notional_usd": 50.25, "time_ms": 1760399990000, "closed_pnl": null, "crossed": false}], "recent_blank_reason": null, "position_blank_reason": null},
  {"symbol": "005380", "name": "현대차", "linked_asset": "xyz:HYUNDAI", "wallet_count": 0, "long_wallets": 0, "short_wallets": 0, "long_notional_usd": 0, "short_notional_usd": 0, "net_notional_usd": 0, "delta_net_notional_usd": null, "notional_long_ratio": null, "top_positions": [], "recent_trade_count": 0, "recent_trade_wallets": 0, "recent_buy_notional_usd": 0, "recent_sell_notional_usd": 0, "recent_net_trade_usd": 0, "recent_trades": [], "recent_blank_reason": null, "position_blank_reason": null},
  {"symbol": "NVDA", "name": "엔비디아", "linked_asset": "xyz:NVDA", "wallet_count": 1, "long_wallets": 1, "short_wallets": 0, "long_notional_usd": 1800.25, "short_notional_usd": 0, "net_notional_usd": 1800.25, "delta_net_notional_usd": null, "notional_long_ratio": 1.0, "top_positions": [{"address": "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "asset": "xyz:NVDA", "side": "LONG", "notional_usd": 1800.25, "entry_price": 175.5, "mark_price": 180.025, "unrealized_pnl": 45.25, "liquidation_price": 120.0, "leverage": null}], "recent_trade_count": 0, "recent_trade_wallets": 0, "recent_buy_notional_usd": 0, "recent_sell_notional_usd": 0, "recent_net_trade_usd": 0, "recent_trades": [], "recent_blank_reason": null, "position_blank_reason": null}
 ],
 "registered_symbols": ["000660", "005380", "005930", "035720", "AAPL", "MSFT", "NVDA"],
 "unmapped_symbols": ["035720", "AAPL", "MSFT"],
 "unmapped_reasons": {"035720": "NO_LISTED_HIP3_ASSET", "AAPL": "NO_LISTED_HIP3_ASSET", "MSFT": "NO_LISTED_HIP3_ASSET"},
 "attempted_wallets": 3,
 "successful_wallets": 2,
 "successful_fill_wallets": 2,
 "errors": ["fills:0xaaaaaa:ValueError", "0xffffff:ReadTimeout"],
 "blank_reason": null,
 "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."
}"#,
            ),
        );
        let post_call = |body: Value| format!("POST {INFO_URL} {body}");
        let expected_calls = vec![
            post_call(meta()),
            format!("GET {LEADERBOARD_URL}?"),
            post_call(state(&b)),
            post_call(fills(&b)),
            post_call(state(&a)),
            post_call(fills(&a)),
            post_call(state(&f)),
            post_call(fills(&f)),
        ];
        assert_eq!(*calls.lock().expect("calls"), expected_calls);
    }

    /// `whale_observed` (the Python unit test's happy path: every read answered, `OBSERVED`) and
    /// `whale_meta_failed_kr_partial` (the `meta` read failing alone: the KR code still maps from
    /// the table, the US ticker is `VENUE_UNIVERSE_UNAVAILABLE`, both wallet reads succeed, and
    /// the status is `PARTIAL` because `errors` is not empty).
    #[tokio::test]
    async fn every_read_answered_is_observed_and_a_meta_failure_alone_is_partial() {
        let b = addr('b');
        let answered = |meta_answer: Result<Value, &'static str>| {
            let mut http = FakeHttp::default();
            post(&mut http, meta(), meta_answer);
            http.answers.insert(
                LEADERBOARD_URL.to_owned(),
                Ok(json!({"leaderboardRows": [{"ethAddress": b, "accountValue": "1200000.5"}]})),
            );
            post(&mut http, state(&b), Ok(state_b()));
            post(&mut http, fills(&b), Ok(fills_b()));
            http
        };
        assert_json_eq(
            &run(
                answered(Ok(universe())),
                &[json!({"symbol": "005930", "name": "삼성전자"})],
            )
            .await,
            &python(
                r#"{
 "schema": "external_position_consensus.v1",
 "status": "OBSERVED",
 "as_of": "2026-10-14T00:00:30+00:00",
 "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
 "source_type": "HL_HIP3_PERP",
 "rows": [
  {"symbol": "005930", "name": "삼성전자", "linked_asset": "xyz:SMSN", "wallet_count": 1, "long_wallets": 1, "short_wallets": 0, "long_notional_usd": 1000.5, "short_notional_usd": 0, "net_notional_usd": 1000.5, "delta_net_notional_usd": null, "notional_long_ratio": 1.0, "top_positions": [{"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SMSN", "side": "LONG", "notional_usd": 1000.5, "entry_price": 480.0, "mark_price": 500.25, "unrealized_pnl": 40.5, "liquidation_price": null, "leverage": 3.0}], "recent_trade_count": 2, "recent_trade_wallets": 1, "recent_buy_notional_usd": 1000.0, "recent_sell_notional_usd": 510.5, "recent_net_trade_usd": 489.5, "recent_trades": [{"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SMSN", "side": "SELL", "direction": "Close Long", "price": 510.5, "size": 1.0, "notional_usd": 510.5, "time_ms": 1760400005000, "closed_pnl": 10.5, "crossed": false}, {"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SMSN", "side": "BUY", "direction": "Open Long", "price": 500.0, "size": 2.0, "notional_usd": 1000.0, "time_ms": 1760400000000, "closed_pnl": 0.0, "crossed": true}], "recent_blank_reason": null, "position_blank_reason": null}
 ],
 "registered_symbols": ["005930"],
 "unmapped_symbols": [],
 "unmapped_reasons": {},
 "attempted_wallets": 1,
 "successful_wallets": 1,
 "successful_fill_wallets": 1,
 "errors": [],
 "blank_reason": null,
 "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."
}"#,
            ),
        );
        assert_json_eq(
            &run(
                answered(Err("RuntimeError")),
                &[json!({"symbol": "000660"}), json!({"symbol": "NVDA"})],
            )
            .await,
            &python(
                r#"{
 "schema": "external_position_consensus.v1",
 "status": "PARTIAL",
 "as_of": "2026-10-14T00:00:30+00:00",
 "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
 "source_type": "HL_HIP3_PERP",
 "rows": [
  {"symbol": "000660", "name": "SK하이닉스", "linked_asset": "xyz:SKHX", "wallet_count": 1, "long_wallets": 0, "short_wallets": 1, "long_notional_usd": 0, "short_notional_usd": 750.0, "net_notional_usd": -750.0, "delta_net_notional_usd": null, "notional_long_ratio": 0.0, "top_positions": [{"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SKHX", "side": "SHORT", "notional_usd": 750.0, "entry_price": 520.1, "mark_price": 500.0, "unrealized_pnl": -30.15, "liquidation_price": 900.5, "leverage": 5.0}], "recent_trade_count": 2, "recent_trade_wallets": 1, "recent_buy_notional_usd": 0, "recent_sell_notional_usd": 50.25, "recent_net_trade_usd": -50.25, "recent_trades": [{"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SKHX", "side": "X", "direction": "", "price": 200.0, "size": 0.5, "notional_usd": 100.0, "time_ms": 1760399990000, "closed_pnl": null, "crossed": true}, {"address": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "asset": "xyz:SKHX", "side": "SELL", "direction": "Open Short", "price": 201.0, "size": 0.25, "notional_usd": 50.25, "time_ms": 1760399990000, "closed_pnl": null, "crossed": false}], "recent_blank_reason": null, "position_blank_reason": null}
 ],
 "registered_symbols": ["000660", "NVDA"],
 "unmapped_symbols": ["NVDA"],
 "unmapped_reasons": {"NVDA": "VENUE_UNIVERSE_UNAVAILABLE"},
 "attempted_wallets": 1,
 "successful_wallets": 1,
 "successful_fill_wallets": 1,
 "errors": ["meta:RuntimeError"],
 "blank_reason": null,
 "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."
}"#,
            ),
        );
    }

    /// `whale_all_failed` (both reads of the one account fail: `UNAVAILABLE`, the books `0`, the
    /// fills `null` with their reason) and `whale_no_accounts` (nobody over the floor: no wallet
    /// read at all, the same blank rows).
    #[tokio::test]
    async fn every_wallet_failing_or_none_over_the_floor_is_unavailable() {
        let a = addr('a');
        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(universe()));
        http.answers.insert(
            LEADERBOARD_URL.to_owned(),
            Ok(json!({"leaderboardRows": [{"ethAddress": a, "accountValue": "250000"}]})),
        );
        post(&mut http, state(&a), Err("HTTPStatusError"));
        // The fills read has no recorded answer: `ConnectError`.
        let section = run(http, &[json!({"symbol": "005930", "name": "삼성전자"})]).await;
        assert_json_eq(
            &section,
            &python(
                r#"{
 "schema": "external_position_consensus.v1",
 "status": "UNAVAILABLE",
 "as_of": "2026-10-14T00:00:30+00:00",
 "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
 "source_type": "HL_HIP3_PERP",
 "rows": [
  {"symbol": "005930", "name": "삼성전자", "linked_asset": "xyz:SMSN", "wallet_count": 0, "long_wallets": 0, "short_wallets": 0, "long_notional_usd": 0, "short_notional_usd": 0, "net_notional_usd": 0, "delta_net_notional_usd": null, "notional_long_ratio": null, "top_positions": [], "recent_trade_count": null, "recent_trade_wallets": null, "recent_buy_notional_usd": null, "recent_sell_notional_usd": null, "recent_net_trade_usd": null, "recent_trades": [], "recent_blank_reason": "체결 조회 전건 실패(관측 불가).", "position_blank_reason": "포지션 조회 전건 실패(관측 불가)."}
 ],
 "registered_symbols": ["005930"],
 "unmapped_symbols": [],
 "unmapped_reasons": {},
 "attempted_wallets": 1,
 "successful_wallets": 0,
 "successful_fill_wallets": 0,
 "errors": ["0xaaaaaa:HTTPStatusError", "fills:0xaaaaaa:ConnectError"],
 "blank_reason": "대형 공개 계정의 xyz 포지션 조회 실패.",
 "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."
}"#,
            ),
        );

        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(universe()));
        http.answers.insert(
            LEADERBOARD_URL.to_owned(),
            Ok(json!({"leaderboardRows": [{"ethAddress": a, "accountValue": "249999.99"}]})),
        );
        let section = run(http, &[json!({"symbol": "000660"})]).await;
        assert_json_eq(
            &section,
            &python(
                r#"{
 "schema": "external_position_consensus.v1",
 "status": "UNAVAILABLE",
 "as_of": "2026-10-14T00:00:30+00:00",
 "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
 "source_type": "HL_HIP3_PERP",
 "rows": [
  {"symbol": "000660", "name": "SK하이닉스", "linked_asset": "xyz:SKHX", "wallet_count": 0, "long_wallets": 0, "short_wallets": 0, "long_notional_usd": 0, "short_notional_usd": 0, "net_notional_usd": 0, "delta_net_notional_usd": null, "notional_long_ratio": null, "top_positions": [], "recent_trade_count": null, "recent_trade_wallets": null, "recent_buy_notional_usd": null, "recent_sell_notional_usd": null, "recent_net_trade_usd": null, "recent_trades": [], "recent_blank_reason": "체결 조회 전건 실패(관측 불가).", "position_blank_reason": "포지션 조회 전건 실패(관측 불가)."}
 ],
 "registered_symbols": ["000660"],
 "unmapped_symbols": [],
 "unmapped_reasons": {},
 "attempted_wallets": 0,
 "successful_wallets": 0,
 "successful_fill_wallets": 0,
 "errors": [],
 "blank_reason": "대형 공개 계정의 xyz 포지션 조회 실패.",
 "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."
}"#,
            ),
        );
    }

    /// `whale_empty_none` / `whale_empty_falsy`: no row with a symbol is the `EMPTY` blank
    /// (no call made); `whale_blank_symbol`: a whitespace symbol is truthy, so the provider runs
    /// and finds no mapping.
    #[tokio::test]
    async fn nothing_registered_is_the_empty_blank() {
        let empty = python(
            r#"{"schema": "external_position_consensus.v1", "status": "EMPTY", "as_of": null, "source": "Hyperliquid public leaderboard + xyz clearinghouseState", "source_type": "HL_HIP3_PERP", "rows": [], "registered_symbols": [], "unmapped_symbols": [], "attempted_wallets": 0, "successful_wallets": 0, "errors": [], "blank_reason": "등록된 주식 심볼이 없어 고래 추적 대상을 만들 수 없습니다.", "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."}"#,
        );
        let http = FakeHttp::default();
        let calls = http.calls.clone();
        assert_json_eq(&run(http.clone(), &[]).await, &empty);
        assert_json_eq(
            &run(
                http,
                &[json!({"symbol": ""}), json!({"name": "x"}), json!("row")],
            )
            .await,
            &empty,
        );
        assert!(calls.lock().expect("calls").is_empty());
        assert_json_eq(
            &stock_whale_blank(
                "등록된 주식 심볼이 없어 고래 추적 대상을 만들 수 없습니다.",
                "EMPTY",
            ),
            &empty,
        );

        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(universe()));
        assert_json_eq(
            &run(http, &[json!({"symbol": "  "})]).await,
            &python(
                r#"{"schema": "external_position_consensus.v1", "status": "EMPTY", "as_of": "2026-10-14T00:00:30+00:00", "source": "Hyperliquid public leaderboard + xyz clearinghouseState", "source_type": "HL_HIP3_PERP", "rows": [], "registered_symbols": [], "unmapped_symbols": [], "unmapped_reasons": {}, "attempted_wallets": 0, "successful_wallets": 0, "successful_fill_wallets": 0, "errors": [], "blank_reason": "등록 종목 중 Hyperliquid HIP-3 매핑 가능 심볼이 없습니다.", "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."}"#,
            ),
        );
    }

    /// `whale_meta_failed` (no universe: a US ticker is never synthesized), `whale_not_listed`
    /// (a ticker the venue does not list, a KR code outside the table, a dotted ticker),
    /// `whale_empty_universe`, and `whale_meta_list_kr_only_meta_failed` (a list-shaped `meta`
    /// answer: the first item's universe).
    #[tokio::test]
    async fn unmapped_symbols_say_why() {
        let mut http = FakeHttp::default();
        post(&mut http, meta(), Err("RuntimeError"));
        assert_json_eq(
            &run(http, &[json!({"symbol": "AAPL", "name": "Apple"})]).await,
            &python(
                r#"{"schema": "external_position_consensus.v1", "status": "UNAVAILABLE", "as_of": "2026-10-14T00:00:30+00:00", "source": "Hyperliquid public leaderboard + xyz clearinghouseState", "source_type": "HL_HIP3_PERP", "rows": [], "registered_symbols": ["AAPL"], "unmapped_symbols": ["AAPL"], "unmapped_reasons": {"AAPL": "VENUE_UNIVERSE_UNAVAILABLE"}, "attempted_wallets": 0, "successful_wallets": 0, "successful_fill_wallets": 0, "errors": ["meta:RuntimeError"], "blank_reason": "xyz 상장 자산 목록 조회 실패(meta:RuntimeError) — 매핑 확인 불가.", "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."}"#,
            ),
        );

        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(universe()));
        assert_json_eq(
            &run(
                http,
                &[
                    json!({"symbol": "TSLA"}),
                    json!({"symbol": "035720", "name": "카카오"}),
                    json!({"symbol": "BRK.B"}),
                ],
            )
            .await,
            &python(
                r#"{"schema": "external_position_consensus.v1", "status": "EMPTY", "as_of": "2026-10-14T00:00:30+00:00", "source": "Hyperliquid public leaderboard + xyz clearinghouseState", "source_type": "HL_HIP3_PERP", "rows": [], "registered_symbols": ["035720", "BRK.B", "TSLA"], "unmapped_symbols": ["035720", "BRK.B", "TSLA"], "unmapped_reasons": {"TSLA": "NO_LISTED_HIP3_ASSET", "035720": "NO_LISTED_HIP3_ASSET", "BRK.B": "NO_LISTED_HIP3_ASSET"}, "attempted_wallets": 0, "successful_wallets": 0, "successful_fill_wallets": 0, "errors": [], "blank_reason": "등록 종목 중 Hyperliquid HIP-3 매핑 가능 심볼이 없습니다.", "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."}"#,
            ),
        );

        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(json!({"universe": []})));
        assert_json_eq(
            &run(http, &[json!({"symbol": "AAPL"})]).await,
            &python(
                r#"{"schema": "external_position_consensus.v1", "status": "UNAVAILABLE", "as_of": "2026-10-14T00:00:30+00:00", "source": "Hyperliquid public leaderboard + xyz clearinghouseState", "source_type": "HL_HIP3_PERP", "rows": [], "registered_symbols": ["AAPL"], "unmapped_symbols": ["AAPL"], "unmapped_reasons": {"AAPL": "VENUE_UNIVERSE_UNAVAILABLE"}, "attempted_wallets": 0, "successful_wallets": 0, "successful_fill_wallets": 0, "errors": ["meta:EMPTY_UNIVERSE"], "blank_reason": "xyz 상장 자산 목록 조회 실패(meta:EMPTY_UNIVERSE) — 매핑 확인 불가.", "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."}"#,
            ),
        );

        let mut http = FakeHttp::default();
        post(
            &mut http,
            meta(),
            Ok(json!([{"universe": [{"name": "xyz:NVDA"}]}, [{"markPx": "1"}]])),
        );
        http.answers.insert(
            LEADERBOARD_URL.to_owned(),
            Ok(json!({"leaderboardRows": []})),
        );
        assert_json_eq(
            &run(
                http,
                &[json!({"symbol": "NVDA"}), json!({"symbol": "005930"})],
            )
            .await,
            &python(
                r#"{
 "schema": "external_position_consensus.v1",
 "status": "UNAVAILABLE",
 "as_of": "2026-10-14T00:00:30+00:00",
 "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
 "source_type": "HL_HIP3_PERP",
 "rows": [
  {"symbol": "NVDA", "name": "NVDA", "linked_asset": "xyz:NVDA", "wallet_count": 0, "long_wallets": 0, "short_wallets": 0, "long_notional_usd": 0, "short_notional_usd": 0, "net_notional_usd": 0, "delta_net_notional_usd": null, "notional_long_ratio": null, "top_positions": [], "recent_trade_count": null, "recent_trade_wallets": null, "recent_buy_notional_usd": null, "recent_sell_notional_usd": null, "recent_net_trade_usd": null, "recent_trades": [], "recent_blank_reason": "체결 조회 전건 실패(관측 불가).", "position_blank_reason": "포지션 조회 전건 실패(관측 불가)."},
  {"symbol": "005930", "name": "삼성전자", "linked_asset": "xyz:SMSN", "wallet_count": 0, "long_wallets": 0, "short_wallets": 0, "long_notional_usd": 0, "short_notional_usd": 0, "net_notional_usd": 0, "delta_net_notional_usd": null, "notional_long_ratio": null, "top_positions": [], "recent_trade_count": null, "recent_trade_wallets": null, "recent_buy_notional_usd": null, "recent_sell_notional_usd": null, "recent_net_trade_usd": null, "recent_trades": [], "recent_blank_reason": "체결 조회 전건 실패(관측 불가).", "position_blank_reason": "포지션 조회 전건 실패(관측 불가)."}
 ],
 "registered_symbols": ["005930", "NVDA"],
 "unmapped_symbols": [],
 "unmapped_reasons": {},
 "attempted_wallets": 0,
 "successful_wallets": 0,
 "successful_fill_wallets": 0,
 "errors": [],
 "blank_reason": "대형 공개 계정의 xyz 포지션 조회 실패.",
 "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."
}"#,
            ),
        );
    }

    /// `whale_leaderboard_timeout`, `whale_leaderboard_shape`, `whale_row_not_mapping`: what
    /// escapes the provider is the blank naming the exception.
    #[tokio::test]
    async fn a_failing_request_is_the_named_blank() {
        let failed = |kind: &str| {
            python(&format!(
                r#"{{"schema": "external_position_consensus.v1", "status": "UNAVAILABLE", "as_of": null, "source": "Hyperliquid public leaderboard + xyz clearinghouseState", "source_type": "HL_HIP3_PERP", "rows": [], "registered_symbols": [], "unmapped_symbols": [], "attempted_wallets": 0, "successful_wallets": 0, "errors": [], "blank_reason": "주식 고래 조회 실패({kind}).", "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다."}}"#
            ))
        };
        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(universe()));
        http.answers
            .insert(LEADERBOARD_URL.to_owned(), Err("ReadTimeout"));
        assert_json_eq(
            &run(http, &[json!({"symbol": "005930"})]).await,
            &failed("ReadTimeout"),
        );

        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(universe()));
        http.answers.insert(
            LEADERBOARD_URL.to_owned(),
            Ok(json!({"leaderboardRows": {"0": 1}})),
        );
        assert_json_eq(
            &run(http, &[json!({"symbol": "005930"})]).await,
            &failed("ValueError"),
        );

        let mut http = FakeHttp::default();
        post(&mut http, meta(), Ok(universe()));
        assert_json_eq(
            &run(http, &[json!({"symbol": "005930"}), json!(["005930"])]).await,
            &failed("AttributeError"),
        );
    }
}
