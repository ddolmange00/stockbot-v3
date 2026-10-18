//! One process for what the Python pair did: the credential-isolated poller
//! (`scripts/ops/toss_position_poller.py` → `scripts/sync_toss_positions.py`)
//! and its keyless consumer (`scripts/ops/toss_snapshot_consumer.py`).
//!
//! ```text
//!  every 90 s (a KR 08:00–20:00 KST or US 04:00–20:00 ET weekday) · else 300 s
//!  · or at once when a marker lands in data/state/toss_refresh_requests/
//!
//!  attempt STARTED ─ GET accounts ─ GET holdings ─ GET buying-power KRW, USD
//!     ─ snapshot + diff vs the latest ─ guard (only the allowlisted calls)
//!     ─ attempt COMMITTING ─ commit {receipt + events, snapshot} (one transaction)
//!     ─ GET orders OPEN + CLOSED (≤ 5 pages) → upsert
//!     ─ order limits: GET commissions (once a KST day), and per held symbol
//!       GET sellable-quantity (every sync) and GET price-limits (once a KST
//!       day) → the `order_limits` row, apart from the snapshot
//!     ─ guard (only the allowlisted calls) ─ attempt SUCCEEDED
//!  follow-up: entry reviews (+ analysis job) ─ daily P&L sample
//!     ─ capital snapshot (+ USD/KRW when USD cash ≠ 0) + capital flow ─ buy-score freeze
//! ```
//!
//! The Python pair handed the follow-up over through a marker file because the
//! follow-up imported the whole trading graph and could not live beside the
//! credential. Here the follow-up is this crate's ledger code — no order path,
//! no KIS client, no surface writer exists in the process — so one process
//! holds the Toss read credential and does both, and the marker hop is gone.
//!
//! Where the port differs from the Python pair, on purpose:
//!
//! * The receipt and the snapshot commit in one SQLite transaction (Python
//!   wrote two files, receipt first).
//! * A timeout or network failure while reading the order history leaves the
//!   orders as they were and the attempt `SUCCEEDED` (Python re-raised it after
//!   the snapshot was already committed, so that sync's follow-up — and its
//!   entry reviews — never ran).
//! * The legacy desk surface rebuild is not a step (see `ledger`).
//! * The order limits (lead 2026-10-14, the order window's preview of a Toss
//!   account) are new: what Toss states a sell or a buy would meet. They are
//!   kept in their own row, never in the snapshot — its identity and its
//!   position events stay the holdings'. A read Toss refuses (an API error) is
//!   that item's `error` {kind, status, code} and the rest go on; a token,
//!   auth or transport failure stops the step (`stopped`), the sync stays
//!   `SUCCEEDED`. Never an order call: the same guard checks every read.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Timelike};
use chrono_tz::{America::New_York, Asia::Seoul};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::client::{TossClient, TossError, Transport, unauthorized_calls};
use crate::env::Credentials;
use crate::ledger::{self, UsdKrw};
use crate::py::{isoformat_utc, kst_date_of};
use crate::snapshot::{
    self, Cash, ContractError, PositionEvent, Receipt, Snapshot, StoredSnapshot, check_stored,
    parse_accounts, parse_holdings, pseudonymous_account_id,
};
use crate::store::ORDER_LIMITS_SCHEMA;
use crate::store::{Store, StoreError};

/// Contract string of the service (`stockctl health`).
pub const SERVICE_CODE: &str = "STOCK_BROKER_VIEW";
/// `_LIVE_INTERVAL_SEC`.
pub const LIVE_INTERVAL: Duration = Duration::from_secs(90);
/// `_IDLE_INTERVAL_SEC`.
pub const IDLE_INTERVAL: Duration = Duration::from_secs(300);
/// The operator's "refresh now" markers (`toss_refresh_requests_dir`).
pub const REFRESH_REQUESTS_REL: &str = "data/state/toss_refresh_requests";
/// `pull_toss_order_history(max_pages=5)`.
pub const ORDER_PAGES: usize = 5;
/// `load_toss_orders(limit=2000)` for the capital-flow attribution.
pub const FLOW_ORDER_LIMIT: usize = 2000;

/// Wall clock, µs since epoch.
pub fn now_us() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

/// A process-unique 32-hex token (`uuid4().hex` stand-in).
pub fn token_hex(tag: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut hash = Sha256::new();
    hash.update(tag.as_bytes());
    hash.update(std::process::id().to_le_bytes());
    hash.update(now_us().to_le_bytes());
    hash.update(NEXT.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    hash.update(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos())
            .to_le_bytes(),
    );
    hex::encode(hash.finalize())[..32].to_string()
}

/// `_session_live(now)`: a KR (08:00–20:00 KST) or US (04:00–20:00 ET)
/// weekday window.
pub fn session_live(at_us: i64) -> bool {
    let Some(moment) = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(at_us) else {
        return false;
    };
    let within =
        |weekday: u32, minutes: u32, open: u32| weekday < 5 && minutes >= open && minutes < 20 * 60;
    let kst = moment.with_timezone(&Seoul);
    let et = moment.with_timezone(&New_York);
    within(
        kst.weekday().num_days_from_monday(),
        kst.hour() * 60 + kst.minute(),
        8 * 60,
    ) || within(
        et.weekday().num_days_from_monday(),
        et.hour() * 60 + et.minute(),
        4 * 60,
    )
}

/// `_interval(now)`.
pub fn interval(at_us: i64) -> Duration {
    if session_live(at_us) {
        LIVE_INTERVAL
    } else {
        IDLE_INTERVAL
    }
}

/// Why a sync failed, as the attempt receipt names it.
#[derive(Debug)]
pub struct SyncFailure {
    /// The Python exception class the same failure raised.
    pub kind: String,
    /// HTTP status, when there was a response.
    pub http_status: Option<u16>,
    /// Broker error code.
    pub error_code: Option<String>,
    /// Safe detail (no value of a response or a credential).
    pub detail: String,
}

impl From<TossError> for SyncFailure {
    fn from(error: TossError) -> SyncFailure {
        SyncFailure {
            kind: error.failure_kind().to_string(),
            http_status: error.http_status(),
            error_code: error.error_code(),
            detail: error.to_string(),
        }
    }
}

impl From<ContractError> for SyncFailure {
    fn from(error: ContractError) -> SyncFailure {
        SyncFailure {
            kind: "ExternalBrokerContractError".into(),
            http_status: None,
            error_code: None,
            detail: error.0,
        }
    }
}

impl From<StoreError> for SyncFailure {
    fn from(error: StoreError) -> SyncFailure {
        SyncFailure {
            kind: "StoreError".into(),
            http_status: None,
            error_code: None,
            detail: error.to_string(),
        }
    }
}

fn failure(kind: &str, detail: &str) -> SyncFailure {
    SyncFailure {
        kind: kind.into(),
        http_status: None,
        error_code: None,
        detail: detail.into(),
    }
}

/// What the follow-up did (the consumer's cycle summary).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FollowUp {
    /// `APPLIED`, or `FAILED` with `failure`.
    pub status: String,
    /// Entry reviews opened or scaled in.
    pub reviews_updated: usize,
    /// Analysis jobs queued.
    pub analysis_jobs: usize,
    /// The day's sample written.
    pub pnl_sample: Option<String>,
    /// Capital status, NAV and flow decision.
    pub capital: Value,
    /// Reviews rewritten by the freeze.
    pub reviews_refreshed: usize,
    /// The step that failed, when one did.
    pub failure: Option<String>,
}

/// One cycle's outcome.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CycleReport {
    /// `at` (Python `isoformat`).
    pub at: String,
    /// `SUCCEEDED` / `FAILED`.
    pub status: String,
    /// The attempt.
    pub attempt_id: String,
    /// The committed snapshot.
    pub snapshot_id: Option<String>,
    /// Positions in it.
    pub position_count: Option<usize>,
    /// Events newly recorded.
    pub events: usize,
    /// Orders upserted (`None`: the history read failed and was left as it was).
    pub orders_upserted: Option<usize>,
    /// `failure_kind`.
    pub failure_kind: Option<String>,
    /// `http_status`.
    pub http_status: Option<u16>,
    /// `error_code`.
    pub error_code: Option<String>,
    /// The follow-up, when the sync committed.
    pub follow_up: Option<FollowUp>,
    /// Wall time of the cycle.
    pub elapsed_ms: u64,
}

/// The paths a cycle reads and writes, below one repository root.
#[derive(Clone, Debug)]
pub struct Paths {
    /// Repository root (`data/` below it).
    pub repo_root: PathBuf,
}

impl Paths {
    /// `data/state`.
    pub fn state_dir(&self) -> PathBuf {
        self.repo_root.join("data/state")
    }
    /// The analysis lake (`data/lake/analysis`: `analysis_deep`, `analysis_scores`).
    pub fn analysis_lake(&self) -> PathBuf {
        self.repo_root
            .join("data")
            .join(stock_analysis::ANALYSIS_LAKE)
    }
    /// The store.
    pub fn store(&self) -> PathBuf {
        self.repo_root.join(crate::store::DB_REL)
    }
    /// The refresh markers.
    pub fn refresh_requests(&self) -> PathBuf {
        self.repo_root.join(REFRESH_REQUESTS_REL)
    }
}

/// The service state.
pub struct Service<T: Transport> {
    /// The store (the only writer).
    pub store: Store,
    client: TossClient<T>,
    salt: Vec<u8>,
    account_seq: i64,
    paths: Paths,
    /// The order limits read once a KST day (module doc).
    daily: DailyLimits,
}

/// The order limits that move once a day, kept for the KST day they were read.
#[derive(Debug, Default)]
struct DailyLimits {
    /// The KST day they belong to.
    day: String,
    /// The account's commission rates (`rows`).
    commissions: Option<Value>,
    /// Price limits by symbol.
    price_limits: std::collections::BTreeMap<String, Value>,
}

/// A read's failure in the limits row: the kind, the HTTP status and the API
/// code — never a message or a URL.
fn limits_error(error: &TossError) -> Value {
    json!({
        "kind": error.failure_kind(),
        "status": error.http_status(),
        "code": error.error_code(),
    })
}

/// A failure that stops the limits step (every further read would meet it):
/// anything but a refusal of that one read.
fn stops(error: &TossError) -> bool {
    !matches!(error, TossError::Api { .. })
}

/// A symbol Toss's query accepts (`^[A-Za-z0-9.\-]+$`, `stock_broker_toss::read`).
fn query_symbol(symbol: &str) -> bool {
    !symbol.is_empty()
        && symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn attempt_doc(
    attempt_id: &str,
    started: &str,
    status: &str,
    requests: &[(String, String)],
    rate_limits: &Value,
) -> serde_json::Map<String, Value> {
    let mut doc = serde_json::Map::new();
    doc.insert(
        "schema_version".into(),
        json!("external_broker_sync_attempt.v1"),
    );
    doc.insert("attempt_id".into(), json!(attempt_id));
    doc.insert("started_at".into(), json!(started));
    doc.insert("completed_at".into(), Value::Null);
    doc.insert("status".into(), json!(status));
    doc.insert("snapshot_id".into(), Value::Null);
    doc.insert("event_receipt_id".into(), Value::Null);
    doc.insert("position_count".into(), Value::Null);
    doc.insert(
        "request_methods".into(),
        json!(requests.iter().map(|(m, _)| m).collect::<Vec<_>>()),
    );
    doc.insert(
        "request_paths".into(),
        json!(requests.iter().map(|(_, p)| p).collect::<Vec<_>>()),
    );
    doc.insert(
        "order_endpoint_calls".into(),
        json!(unauthorized_calls(requests)),
    );
    doc.insert("rate_limits".into(), rate_limits.clone());
    doc.insert("failure_kind".into(), Value::Null);
    doc.insert("http_status".into(), Value::Null);
    doc.insert("error_code".into(), Value::Null);
    doc.insert("last_snapshot_id".into(), Value::Null);
    doc
}

impl<T: Transport> Service<T> {
    /// A service over `store`, reading Toss through `client`.
    pub fn new(
        store: Store,
        client: TossClient<T>,
        credentials: &Credentials,
        account_seq: i64,
        paths: Paths,
    ) -> Self {
        Service {
            store,
            client,
            salt: credentials.salt.bytes().to_vec(),
            account_seq,
            paths,
            daily: DailyLimits::default(),
        }
    }

    /// The order limits of this sync (module doc): `toss_order_limits.v1`.
    async fn read_limits(
        &mut self,
        account_id: &str,
        positions: &[(String, String)],
        observed_at: &str,
    ) -> Value {
        let day = crate::py::kst_date_of(observed_at).unwrap_or_default();
        if self.daily.day != day {
            self.daily = DailyLimits {
                day: day.clone(),
                ..DailyLimits::default()
            };
        }
        let mut stopped: Option<Value> = None;
        let commissions = match &self.daily.commissions {
            Some(rows) => json!({"rows": rows, "read_on": day}),
            None => match self.client.commissions(self.account_seq).await {
                Ok(rows) => {
                    let rows: Vec<Value> = rows
                        .iter()
                        .map(|row| {
                            json!({
                                "market": row.market_country.as_str(),
                                "rate": row.commission_rate.to_string(),
                                "start_date": row.start_date,
                                "end_date": row.end_date,
                            })
                        })
                        .collect();
                    let rows = Value::Array(rows);
                    self.daily.commissions = Some(rows.clone());
                    json!({"rows": rows, "read_on": day})
                }
                Err(error) => {
                    if stops(&error) {
                        stopped = Some(limits_error(&error));
                    }
                    json!({"rows": null, "error": limits_error(&error)})
                }
            },
        };
        let mut symbols = serde_json::Map::new();
        for (symbol, market) in positions {
            if stopped.is_some() {
                break;
            }
            let mut entry = serde_json::Map::new();
            entry.insert("market".into(), json!(market));
            if !query_symbol(symbol) {
                entry.insert(
                    "error".into(),
                    json!({"kind": "InvalidSymbol", "status": null, "code": null}),
                );
                symbols.insert(symbol.clone(), Value::Object(entry));
                continue;
            }
            match self
                .client
                .sellable_quantity(self.account_seq, symbol)
                .await
            {
                Ok(quantity) => {
                    entry.insert("sellable_quantity".into(), json!(quantity.to_string()));
                }
                Err(error) => {
                    entry.insert("sellable_quantity".into(), Value::Null);
                    entry.insert("sellable_error".into(), limits_error(&error));
                    if stops(&error) {
                        stopped = Some(limits_error(&error));
                    }
                }
            }
            if stopped.is_none() {
                if let Some(limit) = self.daily.price_limits.get(symbol) {
                    entry.insert("price_limit".into(), limit.clone());
                } else {
                    match self.client.price_limit(symbol).await {
                        Ok(limit) => {
                            let limit = json!({
                                "upper": limit.upper_limit_price.map(|p| p.to_string()),
                                "lower": limit.lower_limit_price.map(|p| p.to_string()),
                                "currency": limit.currency.as_str(),
                                "timestamp": limit.timestamp,
                                "read_on": day,
                            });
                            self.daily
                                .price_limits
                                .insert(symbol.clone(), limit.clone());
                            entry.insert("price_limit".into(), limit);
                        }
                        Err(error) => {
                            entry.insert("price_limit".into(), Value::Null);
                            entry.insert("price_limit_error".into(), limits_error(&error));
                            if stops(&error) {
                                stopped = Some(limits_error(&error));
                            }
                        }
                    }
                }
            }
            symbols.insert(symbol.clone(), Value::Object(entry));
        }
        json!({
            "schema": ORDER_LIMITS_SCHEMA,
            "account_id": account_id,
            "observed_at": observed_at,
            "kst_date": day,
            "commissions": commissions,
            "symbols": symbols,
            "stopped": stopped,
        })
    }

    fn rate_limits(&self) -> Value {
        serde_json::to_value(&self.client.rate_limits).unwrap_or(Value::Null)
    }

    /// One whole cycle: the credentialed sync, then (when it committed) the
    /// follow-up.
    pub async fn cycle(&mut self) -> CycleReport {
        let clock = std::time::Instant::now();
        let started_us = now_us();
        let started = isoformat_utc(started_us).unwrap_or_default();
        let attempt_id = format!("toss-sync-{}", token_hex("attempt"));
        self.client.begin_cycle();
        let mut report = CycleReport {
            at: started.clone(),
            status: "FAILED".into(),
            attempt_id: attempt_id.clone(),
            snapshot_id: None,
            position_count: None,
            events: 0,
            orders_upserted: None,
            failure_kind: None,
            http_status: None,
            error_code: None,
            follow_up: None,
            elapsed_ms: 0,
        };
        let started_doc = attempt_doc(&attempt_id, &started, "STARTED", &[], &json!({}));
        if let Err(error) = self
            .store
            .put_attempt(&Value::Object(started_doc), started_us)
        {
            report.failure_kind = Some("StoreError".into());
            eprintln!("broker-view: attempt receipt: {error}");
            report.elapsed_ms = elapsed_ms(clock);
            return report;
        }
        match self.sync(&attempt_id, &started).await {
            Ok((stored, receipt, orders)) => {
                report.status = "SUCCEEDED".into();
                report.snapshot_id = Some(stored.snapshot_id.clone());
                report.position_count = stored
                    .doc
                    .get("positions")
                    .and_then(Value::as_array)
                    .map(Vec::len);
                report.events = receipt.events.len();
                report.orders_upserted = orders;
                report.follow_up = Some(
                    self.follow_up(&stored, &receipt.events, orders.is_some())
                        .await,
                );
            }
            Err(failure) => {
                let last = self
                    .store
                    .latest_snapshot()
                    .ok()
                    .flatten()
                    .and_then(|doc| doc.get("snapshot_id").cloned())
                    .unwrap_or(Value::Null);
                let mut doc = attempt_doc(
                    &attempt_id,
                    &started,
                    "FAILED",
                    &self.client.requests,
                    &self.rate_limits(),
                );
                doc.insert("completed_at".into(), json!(isoformat_utc(now_us())));
                doc.insert("failure_kind".into(), json!(failure.kind));
                doc.insert("http_status".into(), json!(failure.http_status));
                doc.insert("error_code".into(), json!(failure.error_code));
                doc.insert("last_snapshot_id".into(), last);
                if let Err(error) = self.store.put_attempt(&Value::Object(doc), now_us()) {
                    eprintln!("broker-view: attempt receipt: {error}");
                }
                eprintln!(
                    "broker-view: sync failed: {} {}",
                    failure.kind, failure.detail
                );
                report.failure_kind = Some(failure.kind);
                report.http_status = failure.http_status;
                report.error_code = failure.error_code;
            }
        }
        report.elapsed_ms = elapsed_ms(clock);
        report
    }

    /// `run_sync_once` + `TossPositionSync.run`.
    async fn sync(
        &mut self,
        attempt_id: &str,
        started: &str,
    ) -> Result<(StoredSnapshot, Receipt, Option<usize>), SyncFailure> {
        let accounts = parse_accounts(&self.client.accounts().await?)?;
        let account = accounts
            .iter()
            .find(|account| account.account_seq == self.account_seq)
            .ok_or_else(|| {
                failure(
                    "ValueError",
                    "configured account_seq was not returned by Toss accounts",
                )
            })?;
        let account_id = pseudonymous_account_id(&account.account_no, &self.salt)?;
        drop(accounts);
        let holdings = parse_holdings(&self.client.holdings(self.account_seq).await?, &account_id)?;
        let krw_text = self.client.buying_power(self.account_seq, false).await?;
        let krw = crate::pydec::PyDec::parse(&krw_text)
            .ok_or_else(|| failure("InvalidOperation", "KRW buying power is not a decimal"))?;
        let usd = match self.client.buying_power(self.account_seq, true).await {
            Ok(text) => crate::pydec::PyDec::parse(&text),
            // `_read_cash`: a Toss API refusal or a bad value is an unknown USD
            // cash (never 0); an auth or transport failure fails the sync.
            Err(TossError::Api { .. }) => None,
            Err(other) => return Err(other.into()),
        };
        let snapshot = Snapshot::build(&account_id, started, holdings, Some(Cash { krw, usd }));
        let previous = self.store.latest_snapshot()?;
        let events = snapshot::diff(previous.as_ref(), &snapshot)?;
        let previous_id = previous
            .as_ref()
            .and_then(|doc| doc.get("snapshot_id"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let sync_id = Receipt::sync_id(
            &account_id,
            started,
            previous_id.as_deref(),
            &snapshot.snapshot_id,
        );
        let ids: Vec<&str> = events.iter().map(|e| e.event_id.as_str()).collect();
        let recorded = self.store.recorded_event_ids(&ids, &sync_id)?;
        let events: Vec<PositionEvent> = events
            .into_iter()
            .filter(|event| !recorded.contains(&event.event_id))
            .collect();
        let receipt = Receipt {
            sync_id: sync_id.clone(),
            account_id: account_id.clone(),
            observed_at: started.to_string(),
            previous_snapshot_id: previous_id.clone(),
            snapshot_id: snapshot.snapshot_id.clone(),
            events,
        };
        if unauthorized_calls(&self.client.requests) > 0 {
            return Err(failure(
                "TossIsolationViolation",
                "isolated Toss process observed an unauthorized HTTP call",
            ));
        }
        let mut committing = attempt_doc(
            attempt_id,
            started,
            "COMMITTING",
            &self.client.requests,
            &self.rate_limits(),
        );
        committing.insert("snapshot_id".into(), json!(snapshot.snapshot_id));
        committing.insert("event_receipt_id".into(), json!(sync_id));
        committing.insert("position_count".into(), json!(snapshot.positions.len()));
        committing.insert("last_snapshot_id".into(), json!(previous_id));
        self.store
            .put_attempt(&Value::Object(committing), now_us())?;
        let doc = snapshot.to_value();
        let fingerprint = stock_broker_toss::model::account_fingerprint(self.account_seq);
        self.store
            .commit_sync(&receipt, &doc, &fingerprint, now_us())?;
        let (orders, order_pages) = self.pull_orders().await;
        let held: std::collections::BTreeMap<String, String> = snapshot
            .positions
            .iter()
            .map(|p| (p.symbol.clone(), p.market.clone()))
            .collect();
        let held: Vec<(String, String)> = held.into_iter().collect();
        let limits = self.read_limits(&account_id, &held, started).await;
        if unauthorized_calls(&self.client.requests) > 0 {
            return Err(failure(
                "TossIsolationViolation",
                "isolated Toss process observed an unauthorized HTTP call",
            ));
        }
        let mut done = attempt_doc(
            attempt_id,
            started,
            "SUCCEEDED",
            &self.client.requests,
            &self.rate_limits(),
        );
        done.insert("completed_at".into(), json!(isoformat_utc(now_us())));
        done.insert("snapshot_id".into(), json!(snapshot.snapshot_id));
        done.insert("event_receipt_id".into(), json!(sync_id));
        done.insert("position_count".into(), json!(snapshot.positions.len()));
        done.insert("last_snapshot_id".into(), json!(snapshot.snapshot_id));
        done.insert("order_pages".into(), order_pages);
        // The limits row is auxiliary: its write failing is stated, never the sync's failure.
        let limits_write = self
            .store
            .put_order_limits(&limits, now_us())
            .err()
            .map(|error| error.to_string());
        done.insert(
            "order_limits".into(),
            json!({
                "symbols": limits["symbols"].as_object().map_or(0, |m| m.len()),
                "stopped": limits["stopped"],
                "write_error": limits_write,
            }),
        );
        self.store.put_attempt(&Value::Object(done), now_us())?;
        let stored = check_stored(&doc)?;
        Ok((stored, receipt, orders))
    }

    /// `pull_toss_order_history` + `upsert_toss_orders`: `None` when the read
    /// failed (the stored orders are left as they were). The second value is
    /// the attempt receipt's `order_pages`: how many closed pages were read,
    /// their row counts and the key names (never values) of the first page's
    /// `result` — every cycle has returned exactly 100 rows and never
    /// `hasNext`, so the receipt shows whether the paging keys are the ones
    /// this reads.
    async fn pull_orders(&mut self) -> (Option<usize>, Value) {
        let mut shape = json!({"pages": 0, "rows": [], "result_keys": null});
        let Ok(open) = self.client.list_orders(self.account_seq, false, None).await else {
            return (None, shape);
        };
        let mut collected: Vec<Value> = ledger::orders_from_page(&open);
        let mut cursor: Option<String> = None;
        for page_no in 0..ORDER_PAGES {
            let Ok(page) = self
                .client
                .list_orders(self.account_seq, true, cursor.as_deref())
                .await
            else {
                return (None, shape);
            };
            let rows = ledger::orders_from_page(&page);
            shape["pages"] = json!(page_no + 1);
            if let Some(counts) = shape["rows"].as_array_mut() {
                counts.push(json!(rows.len()));
            }
            if page_no == 0 {
                shape["result_keys"] = match page.get("result") {
                    Some(Value::Object(map)) => json!(map.keys().collect::<Vec<_>>()),
                    Some(other) => json!(json_kind(other)),
                    None => Value::Null,
                };
            }
            collected.extend(rows);
            let result = page.get("result");
            if result.and_then(|r| r.get("hasNext")) != Some(&Value::Bool(true)) {
                break;
            }
            match result
                .and_then(|r| r.get("nextCursor"))
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
            {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        let rows: Vec<Value> = collected
            .iter()
            .filter_map(|row| {
                if row.get("orderId").is_some() {
                    ledger::parse_toss_order(row)
                } else {
                    row.get("order_id")
                        .and_then(Value::as_str)
                        .map(|_| row.clone())
                }
            })
            .collect();
        match self.store.upsert_orders(&rows, now_us()) {
            Ok(written) => (Some(written), shape),
            Err(error) => {
                eprintln!("broker-view: orders: {error}");
                (None, shape)
            }
        }
    }

    /// The consumer's `run_followup` for this sync. `orders_read` = this
    /// cycle's order-history read succeeded (see [`Self::record_capital`]).
    pub async fn follow_up(
        &mut self,
        stored: &StoredSnapshot,
        events: &[PositionEvent],
        orders_read: bool,
    ) -> FollowUp {
        let mut out = FollowUp {
            status: "APPLIED".into(),
            capital: json!({"status": "NOT_RUN"}),
            ..FollowUp::default()
        };
        match self.apply_events(events, &stored.observed_at) {
            Ok((updated, jobs)) => {
                out.reviews_updated = updated;
                out.analysis_jobs = jobs;
            }
            Err(error) => return failed(out, "entry_reviews", &error),
        }
        match ledger::pnl_sample(stored) {
            Some((day, sample)) => {
                if let Err(error) = self.store.put_pnl_sample(&day, &sample, now_us()) {
                    return failed(out, "pnl_sample", &error);
                }
                out.pnl_sample = Some(day);
            }
            None => return failed(out, "pnl_sample", &"observed_at has no KST day"),
        }
        out.capital = self.record_capital(stored, orders_read).await;
        match self.freeze(now_us()) {
            Ok(count) => out.reviews_refreshed = count,
            Err(error) => return failed(out, "freeze", &error),
        }
        out
    }

    /// `apply_position_events`: (reviews updated, analysis jobs queued).
    fn apply_events(
        &mut self,
        events: &[PositionEvent],
        observed_at: &str,
    ) -> Result<(usize, usize), StoreError> {
        let (mut updated, mut jobs) = (0, 0);
        for event in events {
            match event.event_type.as_str() {
                "NEW" => {
                    let (changed, job) = self.open_review(event, observed_at)?;
                    updated += usize::from(changed);
                    jobs += usize::from(job);
                }
                "INCREASED" => match self.store.entry_review(&event.position_id)? {
                    Some(current) if current.is_object() => {
                        let review = ledger::scaled_in(&current, event, observed_at);
                        self.store
                            .put_entry_review(&event.position_id, &review, now_us())?;
                        updated += 1;
                    }
                    _ => {
                        let (changed, job) = self.open_review(event, observed_at)?;
                        updated += usize::from(changed);
                        jobs += usize::from(job);
                    }
                },
                _ => {}
            }
        }
        Ok((updated, jobs))
    }

    /// `_open_review`: (a review exists now, a job was queued).
    fn open_review(
        &mut self,
        event: &PositionEvent,
        observed_at: &str,
    ) -> Result<(bool, bool), StoreError> {
        if let Some(existing) = self.store.entry_review(&event.position_id)?
            && crate::py::truthy(existing.get("first_seen_at"))
        {
            return Ok((true, false));
        }
        let mut review = ledger::new_review(event, observed_at);
        self.store
            .put_entry_review(&event.position_id, &review, now_us())?;
        let market = ledger::review_market(&event.symbol);
        let request_id = format!("analyze-{}", token_hex(&event.position_id));
        let submitted = ledger::submit_analysis(
            &self.paths.state_dir(),
            market,
            &event.symbol,
            &request_id,
            &isoformat_utc(now_us()).unwrap_or_default(),
        );
        if let Err(reason) = &submitted {
            eprintln!("broker-view: analysis job for a new position not queued: {reason}");
            if let Value::Object(map) = &mut review {
                map.insert("analysis_submit".into(), json!("FAILED"));
            }
            self.store
                .put_entry_review(&event.position_id, &review, now_us())?;
        }
        Ok((true, submitted.is_ok()))
    }

    /// `_record_capital`: never fails the cycle; the summary says what happened.
    ///
    /// The flow test subtracts the settled trades of the window from the cash
    /// move, so it is run only on an order history read this cycle: on the
    /// stored one a trade the failed read missed would be booked as a deposit
    /// or a withdrawal, permanently (the legacy consumer raised and skipped the
    /// whole follow-up there). The cash sample itself is still recorded.
    async fn record_capital(&mut self, stored: &StoredSnapshot, orders_read: bool) -> Value {
        // USD cash or a USD holding is counted at the broker's own USD/KRW (capital_snapshot.v2):
        // Toss `getExchangeRate`'s 매매기준율 `midRate` (the inter-bank mid, as the old Yahoo mark
        // was; `rate` is the buy rate) as of `validFrom` (lead decision 1, 2026-10-18 — the Yahoo
        // `KRW=X` read is gone, its terms forbid automated collection). No answer = no rate: the
        // snapshot says `FX_UNUSABLE` and makes no KRW NAV, never a made-up or kept one.
        let fx: Option<UsdKrw> = if ledger::needs_usdkrw(stored) {
            self.client.usd_krw().await.ok().and_then(|r| {
                Some(UsdKrw {
                    rate: crate::pydec::PyDec::parse(&r.mid_rate.to_string())?,
                    as_of: crate::py::fromisoformat_utc(&r.valid_from)
                        .and_then(|(at_us, _)| isoformat_utc(at_us)),
                })
            })
        } else {
            None
        };
        let Some(capital) = ledger::capital_snapshot(stored, fx.as_ref()) else {
            return json!({"status": "FAILED", "failure_kind": "ValueError"});
        };
        let today = capital["kst_date"].as_str().unwrap_or_default().to_string();
        let result = (|| -> Result<Value, StoreError> {
            self.store.put_capital_sample(&today, &capital, now_us())?;
            let previous = self.store.capital_samples()?.into_iter().rev().find(|row| {
                row.get("kst_date")
                    .and_then(Value::as_str)
                    .is_some_and(|day| day < today.as_str())
            });
            let (flow, reason) = if orders_read {
                let orders = self.store.orders_latest_first(FLOW_ORDER_LIMIT)?;
                ledger::detect_capital_flow(previous.as_ref(), &capital, &orders)
            } else {
                (None, "orders_unavailable")
            };
            let mut recorded = false;
            if let Some(flow) = &flow {
                let existing = self.store.capital_flow_rows()?;
                if let Some((key, row)) = ledger::capital_flow_row(flow, &existing) {
                    let at = isoformat_utc(now_us()).unwrap_or_default();
                    let mut stamped = serde_json::Map::new();
                    stamped.insert("at_utc".into(), json!(at));
                    if let Value::Object(map) = row {
                        stamped.extend(map);
                    }
                    let partition = kst_date_of(&at).unwrap_or_default();
                    self.store.append_capital_flow(
                        &key,
                        &partition,
                        &Value::Object(stamped),
                        now_us(),
                    )?;
                    recorded = true;
                }
            }
            Ok(json!({
                "status": capital.get("status"),
                "nav_krw": capital.get("nav_krw"),
                "flow": flow.as_ref().and_then(|f| f.get("kind")).cloned(),
                "flow_recorded": recorded,
                "flow_reason": reason,
            }))
        })();
        result.unwrap_or_else(|error| {
            eprintln!("broker-view: capital: {error}");
            json!({"status": "FAILED", "failure_kind": "StoreError"})
        })
    }

    /// `freeze_pending_buy_scores`: reviews rewritten (only those that changed
    /// are written).
    fn freeze(&mut self, now: i64) -> Result<usize, StoreError> {
        let lake = self.paths.analysis_lake();
        let mut changed = 0;
        for review in self.store.entry_reviews()? {
            let Some(symbol) = review.get("symbol").and_then(Value::as_str) else {
                continue;
            };
            let Some(position_id) = review.get("position_id").and_then(Value::as_str) else {
                continue;
            };
            let market = review
                .get("market")
                .filter(|m| crate::py::truthy(Some(m)))
                .and_then(crate::py::py_str)
                .unwrap_or_else(|| "KR".to_string());
            let analysis = ledger::read_analysis(&lake, &market, symbol).map_err(StoreError::Io)?;
            let updated = ledger::freeze_review(&review, &analysis, now);
            if updated != review {
                self.store.put_entry_review(position_id, &updated, now)?;
                changed += 1;
            }
        }
        Ok(changed)
    }
}

fn failed(mut out: FollowUp, step: &str, error: &dyn std::fmt::Display) -> FollowUp {
    eprintln!("broker-view: follow-up {step}: {error}");
    out.status = "FAILED".into();
    out.failure = Some(step.to_string());
    out
}

/// The JSON type of a value, for a receipt that must not carry the value.
fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn elapsed_ms(clock: std::time::Instant) -> u64 {
    u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Drains `data/state/toss_refresh_requests/*.json` (`consume_requests`):
/// every marker is deleted; the number of well-formed ones is returned.
pub fn drain_refresh_requests(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut markers: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .collect();
    markers.sort();
    let mut hits = 0;
    for marker in markers {
        let good = std::fs::read(&marker)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|value| value.is_object());
        hits += usize::from(good);
        if let Err(error) = std::fs::remove_file(&marker) {
            eprintln!("broker-view: refresh marker not removed: {error}");
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        crate::py::fromisoformat_utc(text).unwrap().0
    }

    #[test]
    fn the_cadence_is_the_pollers() {
        // Monday 10:00 KST — the KR window.
        assert_eq!(interval(at("2026-09-28T01:00:00Z")), LIVE_INTERVAL);
        // Monday 21:00 KST = 08:00 EDT — the US window.
        assert_eq!(interval(at("2026-09-28T12:00:00Z")), LIVE_INTERVAL);
        // Sunday 12:00 KST = Saturday 23:00 EDT — neither.
        assert_eq!(interval(at("2026-09-27T03:00:00Z")), IDLE_INTERVAL);
        // Tuesday 20:00 EDT = Wednesday 09:00 KST: KR open.
        assert_eq!(interval(at("2026-09-30T00:00:00Z")), LIVE_INTERVAL);
    }
}
