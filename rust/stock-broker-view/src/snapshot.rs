//! The redacted account snapshot and its position-change receipt — the port of
//! `stockbot/shared/contracts/external_broker_snapshot.py` (response contract,
//! `external_broker_snapshot.v1`) and `stockbot/integrations/toss/sync_positions.py`
//! (`TossPositionSync.run`: pseudonymous id, identity digests, diff, event
//! de-duplication).
//!
//! Every identity is Python's: `snapshot_id`, `position_id`, `event_id` and
//! `sync_id` are `<prefix>_` + the first 24 hex of the SHA-256 of the canonical
//! JSON of the same payload, and every decimal is written as Python's
//! `str(Decimal(broker string))`. So a snapshot this crate builds from the same
//! responses carries the same `snapshot_id` as the Python poller's.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::py::{canonical_json, fromisoformat_utc, py_str};
use crate::pydec::PyDec;

/// `external_broker_snapshot.v1`.
pub const SNAPSHOT_SCHEMA: &str = "external_broker_snapshot.v1";
/// `external_broker_sync_receipt.v1`.
pub const RECEIPT_SCHEMA: &str = "external_broker_sync_receipt.v1";

/// A broker response or a stored snapshot that breaks the pinned contract
/// (`ExternalBrokerContractError`). The text names the field, never a value.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ContractError(pub String);

type Result<T> = std::result::Result<T, ContractError>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(ContractError(message.into()))
}

fn object<'a>(value: Option<&'a Value>, name: &str) -> Result<&'a Map<String, Value>> {
    match value {
        Some(Value::Object(map)) => Ok(map),
        _ => fail(format!("{name} must be an object")),
    }
}

/// `_text`: a string that is not blank; kept as given.
fn text(value: Option<&Value>, name: &str) -> Result<String> {
    match value {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
        _ => fail(format!("{name} must be a non-empty string")),
    }
}

/// `_decimal`: a non-empty decimal string, finite.
fn decimal(value: Option<&Value>, name: &str) -> Result<PyDec> {
    match value {
        Some(Value::String(text)) if !text.is_empty() => PyDec::parse(text)
            .ok_or_else(|| ContractError(format!("{name} must be a finite decimal string"))),
        _ => fail(format!("{name} must be a decimal string")),
    }
}

fn nullable_decimal(value: Option<&Value>, name: &str) -> Result<Option<PyDec>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        other => decimal(other, name).map(Some),
    }
}

/// `_digest(prefix, payload)`.
pub fn digest(prefix: &str, payload: &Value) -> String {
    let hash = Sha256::digest(canonical_json(payload).as_bytes());
    format!("{prefix}_{}", &hex::encode(hash)[..24])
}

/// HMAC-SHA256 (RFC 2104) over SHA-256's 64-byte block.
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// `pseudonymous_account_id(account_no, local_salt)`: `toss_acct_` + 24 hex of
/// HMAC-SHA256(salt, account number). The account number itself never leaves
/// this function.
pub fn pseudonymous_account_id(account_no: &str, local_salt: &[u8]) -> Result<String> {
    if account_no.is_empty() {
        return fail("account_no must be non-empty");
    }
    if local_salt.len() < 16 {
        return fail("local_salt must contain at least 16 bytes");
    }
    let mac = hmac_sha256(local_salt, account_no.as_bytes());
    Ok(format!("toss_acct_{}", &hex::encode(mac)[..24]))
}

// ── the response contract ───────────────────────────────────────────────────

/// One account of `GET /api/v1/accounts`. `account_no` is transient: it is
/// hashed and dropped, never stored or logged.
#[derive(Clone)]
pub struct TossAccount {
    /// The raw account number (redacted in `Debug`).
    pub account_no: String,
    /// `accountSeq`.
    pub account_seq: i64,
    /// `accountType`.
    pub account_type: String,
}

impl std::fmt::Debug for TossAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TossAccount")
            .field("account_no", &"<redacted>")
            .field("account_seq", &self.account_seq)
            .field("account_type", &self.account_type)
            .finish()
    }
}

/// `TossAccount.parse_many`.
pub fn parse_accounts(response: &Value) -> Result<Vec<TossAccount>> {
    let doc = object(Some(response), "accounts response")?;
    let Some(Value::Array(rows)) = doc.get("result") else {
        return fail("accounts result must be an array");
    };
    rows.iter()
        .map(|row| {
            let row = object(Some(row), "account")?;
            let seq = match row.get("accountSeq") {
                Some(Value::Number(n)) if n.is_i64() => n.as_i64().unwrap_or_default(),
                _ => return fail("accountSeq must be an integer"),
            };
            Ok(TossAccount {
                account_no: text(row.get("accountNo"), "accountNo")?,
                account_seq: seq,
                account_type: text(row.get("accountType"), "accountType")?,
            })
        })
        .collect()
}

/// `CurrencyAmounts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrencyAmounts {
    /// `krw`.
    pub krw: PyDec,
    /// `usd` (nullable).
    pub usd: Option<PyDec>,
}

fn currency_amounts(value: Option<&Value>, name: &str) -> Result<CurrencyAmounts> {
    let doc = object(value, name)?;
    Ok(CurrencyAmounts {
        krw: decimal(doc.get("krw"), &format!("{name}.krw"))?,
        usd: nullable_decimal(doc.get("usd"), &format!("{name}.usd"))?,
    })
}

/// One position as the snapshot stores it (`ExternalPosition.to_dict`), its
/// amounts already Python's decimal text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    /// `position_id`.
    pub position_id: String,
    /// `symbol`.
    pub symbol: String,
    /// `market` (`marketCountry`).
    pub market: String,
    /// `currency`.
    pub currency: String,
    /// `market_value.amount`.
    pub market_value: PyDec,
    /// The stored row.
    pub row: Value,
}

/// `GET /api/v1/holdings` → the positions of `account_id` and the KRW overview.
pub struct Holdings {
    /// Sorted by `position_id`.
    pub positions: Vec<Position>,
    /// `ExternalBrokerTotals.to_dict()`.
    pub totals: Value,
    /// `totals.market_krw`.
    pub market_krw: PyDec,
}

/// `TossHoldingsOverview.from_api_response` + `_position` + the totals.
pub fn parse_holdings(response: &Value, account_id: &str) -> Result<Holdings> {
    let result = object(
        object(Some(response), "holdings response")?.get("result"),
        "result",
    )?;
    let Some(Value::Array(items)) = result.get("items") else {
        return fail("holdings items must be an array");
    };
    let purchase = currency_amounts(result.get("totalPurchaseAmount"), "totalPurchaseAmount")?;
    let market_value = object(result.get("marketValue"), "overview.marketValue")?;
    let market = currency_amounts(market_value.get("amount"), "marketValue.amount")?;
    currency_amounts(
        market_value.get("amountAfterCost"),
        "marketValue.amountAfterCost",
    )?;
    let profit = object(result.get("profitLoss"), "overview.profitLoss")?;
    let pnl = currency_amounts(profit.get("amount"), "profitLoss.amount")?;
    currency_amounts(profit.get("amountAfterCost"), "profitLoss.amountAfterCost")?;
    let pnl_rate = decimal(profit.get("rate"), "overview.profitLoss.rate")?;
    decimal(
        profit.get("rateAfterCost"),
        "overview.profitLoss.rateAfterCost",
    )?;
    let daily = object(result.get("dailyProfitLoss"), "overview.dailyProfitLoss")?;
    let daily_amount = currency_amounts(daily.get("amount"), "dailyProfitLoss.amount")?;
    let daily_rate = decimal(daily.get("rate"), "overview.dailyProfitLoss.rate")?;
    let mut positions = items
        .iter()
        .map(|item| holding(item, account_id))
        .collect::<Result<Vec<_>>>()?;
    positions.sort_by(|a, b| a.position_id.cmp(&b.position_id));
    let totals = json!({
        "purchase_krw": purchase.krw.to_string(),
        "market_krw": market.krw.to_string(),
        "pnl_krw": pnl.krw.to_string(),
        "pnl_rate": pnl_rate.to_string(),
        "daily_pnl_krw": daily_amount.krw.to_string(),
        "daily_pnl_rate": daily_rate.to_string(),
    });
    Ok(Holdings {
        positions,
        totals,
        market_krw: market.krw,
    })
}

fn holding(item: &Value, account_id: &str) -> Result<Position> {
    let doc = object(Some(item), "holding")?;
    let symbol = text(doc.get("symbol"), "symbol")?;
    let name = text(doc.get("name"), "name")?;
    let market = text(doc.get("marketCountry"), "marketCountry")?;
    let currency = text(doc.get("currency"), "currency")?;
    let quantity = decimal(doc.get("quantity"), "quantity")?;
    let last_price = decimal(doc.get("lastPrice"), "lastPrice")?;
    let average = decimal(doc.get("averagePurchasePrice"), "averagePurchasePrice")?;
    let mv = object(doc.get("marketValue"), "marketValue")?;
    let purchase_amount = decimal(mv.get("purchaseAmount"), "marketValue.purchaseAmount")?;
    let amount = decimal(mv.get("amount"), "marketValue.amount")?;
    let amount_after = decimal(mv.get("amountAfterCost"), "marketValue.amountAfterCost")?;
    let pl = object(doc.get("profitLoss"), "profitLoss")?;
    let pl_amount = decimal(pl.get("amount"), "profitLoss.amount")?;
    let pl_after = decimal(pl.get("amountAfterCost"), "profitLoss.amountAfterCost")?;
    let pl_rate = decimal(pl.get("rate"), "profitLoss.rate")?;
    let pl_rate_after = decimal(pl.get("rateAfterCost"), "profitLoss.rateAfterCost")?;
    let daily = object(doc.get("dailyProfitLoss"), "dailyProfitLoss")?;
    let daily_amount = decimal(daily.get("amount"), "dailyProfitLoss.amount")?;
    let daily_rate = decimal(daily.get("rate"), "dailyProfitLoss.rate")?;
    let cost = object(doc.get("cost"), "cost")?;
    let commission = decimal(cost.get("commission"), "cost.commission")?;
    let tax = nullable_decimal(cost.get("tax"), "cost.tax")?;
    let position_id = digest("external_pos", &json!(["TOSS", account_id, market, symbol]));
    let row = json!({
        "position_id": position_id,
        "symbol": symbol,
        "name": name,
        "market": market,
        "currency": currency,
        "quantity": quantity.to_string(),
        "current_price": last_price.to_string(),
        "actual_avg_entry": average.to_string(),
        "market_value": {
            "purchase_amount": purchase_amount.to_string(),
            "amount": amount.to_string(),
            "amount_after_cost": amount_after.to_string(),
        },
        "profit_loss": {
            "amount": pl_amount.to_string(),
            "amount_after_cost": pl_after.to_string(),
            "rate": pl_rate.to_string(),
            "rate_after_cost": pl_rate_after.to_string(),
        },
        "daily_profit_loss": {
            "amount": daily_amount.to_string(),
            "rate": daily_rate.to_string(),
        },
        "cost": {
            "commission": commission.to_string(),
            "tax": tax.map(|t| t.to_string()),
        },
        "ownership": "MANUAL_EXTERNAL",
        "execution_authority": "ADVISORY_ONLY",
    });
    Ok(Position {
        position_id,
        symbol,
        market,
        currency,
        market_value: amount,
        row,
    })
}

/// `buying_power(...)["result"]["cashBuyingPower"]` — a non-empty string, or
/// `Err` (`malformed-response`).
pub fn parse_buying_power(response: &Value) -> Result<String> {
    match response
        .get("result")
        .and_then(Value::as_object)
        .and_then(|result| result.get("cashBuyingPower"))
    {
        Some(Value::String(cash)) if !cash.is_empty() => Ok(cash.clone()),
        _ => fail("malformed-response"),
    }
}

// ── the snapshot and its receipt ────────────────────────────────────────────

/// Official cash buying power: KRW, and USD or `None` (never a made-up 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cash {
    /// KRW.
    pub krw: PyDec,
    /// USD, when its read succeeded.
    pub usd: Option<PyDec>,
}

impl Cash {
    /// `ExternalBrokerCash.to_dict()`.
    pub fn to_value(&self) -> Value {
        json!({"krw": self.krw.to_string(), "usd": self.usd.as_ref().map(ToString::to_string)})
    }
}

/// One sync's committed snapshot.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// `snapshot_id`.
    pub snapshot_id: String,
    /// `account_id`.
    pub account_id: String,
    /// `observed_at` (Python `isoformat()`).
    pub observed_at: String,
    /// Positions, sorted by id.
    pub positions: Vec<Position>,
    /// Cash, when read.
    pub cash: Option<Cash>,
    /// `totals` (`ExternalBrokerTotals.to_dict()`).
    pub totals: Value,
    /// `totals.market_krw`.
    pub market_krw: PyDec,
}

impl Snapshot {
    /// Builds the snapshot and its content identity (`snapshot_id` hashes
    /// broker, account, positions, cash and totals — not the time).
    pub fn build(
        account_id: &str,
        observed_at: &str,
        holdings: Holdings,
        cash: Option<Cash>,
    ) -> Snapshot {
        let identity = json!({
            "broker": "TOSS",
            "account_id": account_id,
            "positions": holdings.positions.iter().map(|p| p.row.clone()).collect::<Vec<_>>(),
            "cash": cash.as_ref().map(Cash::to_value),
            "totals": holdings.totals,
        });
        Snapshot {
            snapshot_id: digest("external_snapshot", &identity),
            account_id: account_id.to_string(),
            observed_at: observed_at.to_string(),
            positions: holdings.positions,
            cash,
            totals: holdings.totals,
            market_krw: holdings.market_krw,
        }
    }

    /// `ExternalBrokerSnapshot.to_dict()`.
    pub fn to_value(&self) -> Value {
        let mut doc = json!({
            "schema_version": SNAPSHOT_SCHEMA,
            "snapshot_id": self.snapshot_id,
            "broker": "TOSS",
            "account_id": self.account_id,
            "observed_at": self.observed_at,
            "status": "LIVE",
            "positions": self.positions.iter().map(|p| p.row.clone()).collect::<Vec<_>>(),
        });
        if let Value::Object(map) = &mut doc {
            if let Some(cash) = &self.cash {
                map.insert("cash".into(), cash.to_value());
            }
            map.insert("totals".into(), self.totals.clone());
        }
        doc
    }

    /// The set of markets of the positions, sorted.
    pub fn markets(&self) -> Vec<String> {
        self.positions
            .iter()
            .map(|p| p.market.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

/// One position change (`ExternalPositionEvent`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionEvent {
    /// `event_id`.
    pub event_id: String,
    /// `NEW` · `CLOSED` · `INCREASED` · `REDUCED` · `AVG_PRICE_CHANGED`.
    pub event_type: String,
    /// `position_id`.
    pub position_id: String,
    /// `symbol`.
    pub symbol: String,
    /// `before_quantity`.
    pub before_quantity: Option<String>,
    /// `after_quantity`.
    pub after_quantity: Option<String>,
    /// `before_avg_entry`.
    pub before_avg_entry: Option<String>,
    /// `after_avg_entry`.
    pub after_avg_entry: Option<String>,
}

impl PositionEvent {
    /// `ExternalPositionEvent.to_dict()`.
    pub fn to_value(&self) -> Value {
        json!({
            "event_id": self.event_id,
            "event_type": self.event_type,
            "position_id": self.position_id,
            "symbol": self.symbol,
            "before_quantity": self.before_quantity,
            "after_quantity": self.after_quantity,
            "before_avg_entry": self.before_avg_entry,
            "after_avg_entry": self.after_avg_entry,
        })
    }

    /// Reads a stored event row back.
    pub fn from_value(value: &Value) -> Option<PositionEvent> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        Some(PositionEvent {
            event_id: text("event_id")?,
            event_type: text("event_type").unwrap_or_default(),
            position_id: text("position_id").unwrap_or_default(),
            symbol: text("symbol").unwrap_or_default(),
            before_quantity: text("before_quantity"),
            after_quantity: text("after_quantity"),
            before_avg_entry: text("before_avg_entry"),
            after_avg_entry: text("after_avg_entry"),
        })
    }
}

/// `_prior_positions(previous)`.
fn prior_positions(previous: Option<&Value>) -> BTreeMap<String, Value> {
    previous
        .and_then(|doc| doc.get("positions"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    Some((row.get("position_id")?.as_str()?.to_string(), row.clone()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn field_str(row: Option<&Value>, key: &str) -> Option<String> {
    row.map(|row| py_str(row.get(key).unwrap_or(&Value::Null)).unwrap_or_else(|| "None".into()))
}

/// `_diff(previous, snapshot)`: events in `position_id` order.
///
/// # Errors
///
/// A previous or current quantity that is not a decimal (Python raises
/// `InvalidOperation` and the sync fails).
pub fn diff(previous: Option<&Value>, snapshot: &Snapshot) -> Result<Vec<PositionEvent>> {
    let old = prior_positions(previous);
    let new: BTreeMap<String, Value> = snapshot
        .positions
        .iter()
        .map(|p| (p.position_id.clone(), p.row.clone()))
        .collect();
    let previous_id = previous
        .and_then(|doc| doc.get("snapshot_id"))
        .cloned()
        .unwrap_or(Value::Null);
    let ids: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let mut events = Vec::new();
    for position_id in ids {
        let before = old.get(position_id);
        let after = new.get(position_id);
        let symbol = after
            .or(before)
            .and_then(|row| row.get("symbol"))
            .filter(|value| crate::py::truthy(Some(value)))
            .and_then(py_str)
            .unwrap_or_else(|| "UNKNOWN".to_string());
        let event = |kind: &str, before: Option<&Value>, after: Option<&Value>| PositionEvent {
            event_id: digest(
                "external_event",
                &json!([previous_id, snapshot.snapshot_id, position_id, kind]),
            ),
            event_type: kind.to_string(),
            position_id: position_id.clone(),
            symbol: symbol.clone(),
            before_quantity: field_str(before, "quantity"),
            after_quantity: field_str(after, "quantity"),
            before_avg_entry: field_str(before, "actual_avg_entry"),
            after_avg_entry: field_str(after, "actual_avg_entry"),
        };
        match (before, after) {
            (None, Some(after)) => events.push(event("NEW", None, Some(after))),
            (Some(before), None) => events.push(event("CLOSED", Some(before), None)),
            (Some(before), Some(after)) => {
                let quantity = |row: &Value| -> Result<PyDec> {
                    let text = field_str(Some(row), "quantity").unwrap_or_default();
                    PyDec::parse(&text)
                        .ok_or_else(|| ContractError("quantity is not a decimal".into()))
                };
                let (was, now) = (quantity(before)?, quantity(after)?);
                match now.cmp_value(&was) {
                    std::cmp::Ordering::Greater => {
                        events.push(event("INCREASED", Some(before), Some(after)));
                    }
                    std::cmp::Ordering::Less => {
                        events.push(event("REDUCED", Some(before), Some(after)));
                    }
                    std::cmp::Ordering::Equal => {}
                }
                if field_str(Some(after), "actual_avg_entry")
                    != field_str(Some(before), "actual_avg_entry")
                {
                    events.push(event("AVG_PRICE_CHANGED", Some(before), Some(after)));
                }
            }
            (None, None) => {}
        }
    }
    Ok(events)
}

/// One sync's receipt (`ExternalBrokerSyncReceipt`).
#[derive(Clone, Debug)]
pub struct Receipt {
    /// `sync_id`.
    pub sync_id: String,
    /// `account_id`.
    pub account_id: String,
    /// `observed_at`.
    pub observed_at: String,
    /// `previous_snapshot_id`.
    pub previous_snapshot_id: Option<String>,
    /// `snapshot_id`.
    pub snapshot_id: String,
    /// The events no earlier receipt recorded.
    pub events: Vec<PositionEvent>,
}

impl Receipt {
    /// The receipt identity (`_digest("external_sync", …)`).
    pub fn sync_id(
        account_id: &str,
        observed_at: &str,
        previous_snapshot_id: Option<&str>,
        snapshot_id: &str,
    ) -> String {
        digest(
            "external_sync",
            &json!([account_id, observed_at, previous_snapshot_id, snapshot_id]),
        )
    }

    /// `ExternalBrokerSyncReceipt.to_dict()`.
    pub fn to_value(&self) -> Value {
        json!({
            "schema_version": RECEIPT_SCHEMA,
            "sync_id": self.sync_id,
            "broker": "TOSS",
            "account_id": self.account_id,
            "observed_at": self.observed_at,
            "previous_snapshot_id": self.previous_snapshot_id,
            "snapshot_id": self.snapshot_id,
            "events": self.events.iter().map(PositionEvent::to_value).collect::<Vec<_>>(),
        })
    }
}

// ── reading a stored snapshot back ──────────────────────────────────────────

/// A stored snapshot, checked the way `ExternalBrokerSnapshot.from_dict`
/// checks it — what the follow-up reads.
#[derive(Clone, Debug)]
pub struct StoredSnapshot {
    /// The document.
    pub doc: Value,
    /// `snapshot_id`.
    pub snapshot_id: String,
    /// `observed_at`.
    pub observed_at: String,
}

/// `ExternalBrokerSnapshot.from_dict` (the checks, not a new object).
pub fn check_stored(doc: &Value) -> Result<StoredSnapshot> {
    let map = object(Some(doc), "external broker snapshot")?;
    if text(map.get("schema_version"), "schema_version")? != SNAPSHOT_SCHEMA {
        return fail("unsupported external broker snapshot schema");
    }
    let snapshot_id = text(map.get("snapshot_id"), "snapshot_id")?;
    if text(map.get("broker"), "broker")? != "TOSS" {
        return fail("broker must be TOSS");
    }
    text(map.get("account_id"), "account_id")?;
    let observed_at = text(map.get("observed_at"), "observed_at")?;
    match fromisoformat_utc(&observed_at) {
        Some((_, true)) => {}
        Some((_, false)) => return fail("observed_at must include timezone"),
        None => return fail("observed_at must be ISO-8601"),
    }
    if text(map.get("status"), "status")? != "LIVE" {
        return fail("new external snapshot status must be LIVE");
    }
    let Some(Value::Array(positions)) = map.get("positions") else {
        return fail("positions must be an array");
    };
    for row in positions {
        let row = object(Some(row), "external position")?;
        for key in ["position_id", "symbol", "name", "market", "currency"] {
            text(row.get(key), key)?;
        }
        for key in ["quantity", "current_price", "actual_avg_entry"] {
            decimal(row.get(key), key)?;
        }
        let blocks: [(&str, &[&str]); 4] = [
            (
                "market_value",
                &["purchase_amount", "amount", "amount_after_cost"],
            ),
            (
                "profit_loss",
                &["amount", "amount_after_cost", "rate", "rate_after_cost"],
            ),
            ("daily_profit_loss", &["amount", "rate"]),
            ("cost", &["commission"]),
        ];
        for (block, keys) in blocks {
            let inner = object(row.get(block), block)?;
            for key in keys {
                decimal(inner.get(*key), &format!("{block}.{key}"))?;
            }
        }
        nullable_decimal(object(row.get("cost"), "cost")?.get("tax"), "cost.tax")?;
        if text(row.get("ownership"), "ownership")? != "MANUAL_EXTERNAL" {
            return fail("external ownership must be MANUAL_EXTERNAL");
        }
        if text(row.get("execution_authority"), "execution_authority")? != "ADVISORY_ONLY" {
            return fail("external execution_authority must be ADVISORY_ONLY");
        }
    }
    if let Some(cash) = map.get("cash").filter(|v| !v.is_null()) {
        let cash = object(Some(cash), "cash")?;
        decimal(cash.get("krw"), "cash.krw")?;
        nullable_decimal(cash.get("usd"), "cash.usd")?;
    }
    if let Some(totals) = map.get("totals").filter(|v| !v.is_null()) {
        let totals = object(Some(totals), "totals")?;
        for key in [
            "purchase_krw",
            "market_krw",
            "pnl_krw",
            "pnl_rate",
            "daily_pnl_krw",
            "daily_pnl_rate",
        ] {
            decimal(totals.get(key), &format!("totals.{key}"))?;
        }
    }
    Ok(StoredSnapshot {
        doc: doc.clone(),
        snapshot_id,
        observed_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231_case_2() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
