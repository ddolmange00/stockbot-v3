//! The market-map sweep: the whole map's latest prices once a cycle, for the
//! desk's intraday map (정민님 2026-10-12 15:0x ①②, `docs/research/2026-10-12-briefing-split-atlas-memo.md` §9–10).
//!
//! ```text
//!  stock-surface serve (atlas) ──atomic write──▶ <state-dir>/sweep_demand.v1.json (lease)
//!                                                         │ read, polled
//!                                                         ▼
//!  stock-stream (supervised) ── live::sweep: KIS REST (own pacer, ≤ 3 calls/s)
//!                                                         │
//!                                                         ▼
//!                               <state-dir>/live_sweep.v1.sqlite ──▶ stock-surface ui.atlas_intraday.v1
//! ```
//!
//! # A display tier, not the HOT stream
//!
//! The socket's slots stay the runner's (HOT symbols only — ARCHITECTURE
//! "STREAM"); this tier is REST, display only, and the runner never reads its
//! file. The surface picks what is swept (it holds the atlas); this module adds
//! no market semantics: it asks KIS and stores what KIS answered, as given.
//!
//! # What a cycle costs
//!
//! Per market, every `cadence_s` of the demand while the market's regular
//! session runs (from its second minute — the first minute's answers may still
//! carry the previous session):
//!
//! | tier | TR | calls |
//! |---|---|---|
//! | `INDEX` (KR) | `FHPUP02100000` inquire-index-price, one KIS industry code a call | one per code |
//! | `STOCK` KR | `FHKST11300006` intstock-multprice, [`KR_BULK_MAX`] codes a call | codes ÷ 30 |
//! | `STOCK` US | `HHDFS00000300` price, one symbol a call | one per symbol |
//!
//! Inside a quiet window ([`QuietWindow`], KST — the host's task clock, around
//! the data jobs that spend the same key) the `STOCK` tier runs only every
//! [`QUIET_EVERY`]th cycle; the `INDEX` tier always runs. A rate refusal
//! (`EGW00201`) halves the client's pace for its penalty (`crate::rest`), and
//! every cycle row counts the refusals it met.
//!
//! # A view, not a record
//!
//! The file is a cache for the desk: no generation, no point-in-time claim;
//! the day's minute history is the after-close `M1` backfill's. Index minutes
//! are kept [`INDEX_KEEP_NS`] (the day's tails); a stock keeps its latest row.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use stock_data::calendar::session::{local_datetime, local_minute, market_tz};
use stock_domain::market::MarketId;
use stock_provider::kis::symbols::to_kis_us;
use tokio::sync::watch;

use crate::error::StreamError;
use crate::hot::{UsVenue, is_krx_short_code};
use crate::live::demand::valid_symbol;
use crate::live::session::DisplaySession;
use crate::live::watch::LiveCalendars;
use crate::tape::{QuoteApi, decimal_at};

/// Schema tag of the demand document.
pub const SWEEP_DEMAND_SCHEMA: &str = "sweep_demand.v1";
/// Demand file name below the state directory.
pub const SWEEP_DEMAND_FILE: &str = "sweep_demand.v1.json";
/// The lease the surface writes past its instant.
pub const SWEEP_DEMAND_LEASE_NS: i64 = 10 * 60 * 1_000_000_000;
/// How often the surface renews the document.
pub const SWEEP_DEMAND_RENEW_NS: i64 = 60 * 1_000_000_000;
/// The store's file name below the state directory.
pub const SWEEP_STORE_FILE: &str = "live_sweep.v1.sqlite";
/// `meta.schema`.
pub const SWEEP_STORE_SCHEMA: &str = "live_sweep.v1";
/// Default calls per second the sweep spends of the app key.
pub const DEFAULT_SWEEP_RATE_PER_SEC: u32 = 3;
/// Codes one `FHKST11300006` call carries at most.
pub const KR_BULK_MAX: usize = 30;
/// Inside a quiet window the stock tier runs every this-many cycles.
pub const QUIET_EVERY: u64 = 3;
/// Index minutes older than this are pruned.
pub const INDEX_KEEP_NS: i64 = 3 * 86_400 * 1_000_000_000;
/// The shortest cadence a demand may ask for.
pub const MIN_CADENCE_S: u32 = 30;
/// How often the loop looks at the clock, the demand and the shutdown flag.
pub const SWEEP_TICK: Duration = Duration::from_secs(1);
/// Index values carry two decimals.
pub const INDEX_SCALE: u8 = 2;
/// KR prices are whole won.
pub const KR_PRICE_SCALE: u8 = 0;
/// US prices carry four decimals.
pub const US_PRICE_SCALE: u8 = 4;

/// KR multi-price (`koreainvestment/open-trading-api` `examples_llm/domestic_stock/intstock_multprice`).
pub const KR_MULTI_PATH: &str = "/uapi/domestic-stock/v1/quotations/intstock-multprice";
/// Its TR.
pub const KR_MULTI_TR: &str = "FHKST11300006";
/// KR industry index price (the market-context provider's call for 0001/1001).
pub const KR_INDEX_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-index-price";
/// Its TR.
pub const KR_INDEX_TR: &str = "FHPUP02100000";
/// Overseas price (`stockbot/markets/us/sources/kis_us_realtime.py`).
pub const US_PRICE_PATH: &str = "/uapi/overseas-price/v1/quotations/price";
/// Its TR.
pub const US_PRICE_TR: &str = "HHDFS00000300";

const MINUTE_NS: i64 = 60 * 1_000_000_000;
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

// ── demand ───────────────────────────────────────────────────────────────────

/// One swept instrument.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepInstrument {
    /// KR six-character code or US ticker, upper-case.
    pub symbol: String,
    /// US listing venue (`NAS`/`NYS`/`AMS`) when the surface knows it; else
    /// the collector's `--us-venues` table answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
}

/// One market's part of the demand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepMarket {
    /// `KR` or `US`.
    pub market: MarketId,
    /// Seconds between cycle starts (at least [`MIN_CADENCE_S`]).
    pub cadence_s: u32,
    /// KR industry codes (four digits) swept by the `INDEX` tier.
    #[serde(default)]
    pub indices: Vec<String>,
    /// Instruments swept by the `STOCK` tier.
    pub instruments: Vec<SweepInstrument>,
    /// How the surface chose them, in the words the desk shows.
    pub basis: String,
}

/// `sweep_demand.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepDemandDocument {
    /// Always [`SWEEP_DEMAND_SCHEMA`].
    pub schema: String,
    /// The writer's instant, Unix ns.
    pub written_at_ns: i64,
    /// The lease: the collector stops sweeping after this instant.
    pub expires_at_ns: i64,
    /// Who wrote it.
    pub producer: String,
    /// One entry per market.
    pub markets: Vec<SweepMarket>,
}

/// Where the demand lives.
pub fn sweep_demand_path(state_dir: &Path) -> PathBuf {
    state_dir.join(SWEEP_DEMAND_FILE)
}

fn demand_error(reason: impl Into<String>) -> StreamError {
    StreamError::Config {
        field: "sweep demand",
        reason: reason.into(),
    }
}

impl SweepDemandDocument {
    /// A document leased [`SWEEP_DEMAND_LEASE_NS`] past `written_at_ns`.
    pub fn new(
        written_at_ns: i64,
        producer: impl Into<String>,
        markets: Vec<SweepMarket>,
    ) -> SweepDemandDocument {
        SweepDemandDocument {
            schema: SWEEP_DEMAND_SCHEMA.to_string(),
            written_at_ns,
            expires_at_ns: written_at_ns.saturating_add(SWEEP_DEMAND_LEASE_NS),
            producer: producer.into(),
            markets,
        }
    }

    /// Parses and checks a document.
    ///
    /// # Errors
    ///
    /// [`StreamError::Config`] for invalid JSON, another schema, an unknown
    /// key, a non-positive instant or a market named twice.
    pub fn parse(bytes: &[u8]) -> Result<SweepDemandDocument, StreamError> {
        let document: SweepDemandDocument = serde_json::from_slice(bytes).map_err(|error| {
            demand_error(format!("not a {SWEEP_DEMAND_SCHEMA} document: {error}"))
        })?;
        if document.schema != SWEEP_DEMAND_SCHEMA {
            return Err(demand_error(format!(
                "schema {:?} is not {SWEEP_DEMAND_SCHEMA}",
                document.schema
            )));
        }
        if document.written_at_ns <= 0 {
            return Err(demand_error("written_at_ns must be Unix nanoseconds"));
        }
        let mut seen = Vec::new();
        for market in &document.markets {
            if seen.contains(&market.market) {
                return Err(demand_error(format!(
                    "{} is named twice",
                    market.market.code()
                )));
            }
            seen.push(market.market);
        }
        Ok(document)
    }

    /// Reads `<state-dir>/sweep_demand.v1.json`; `Ok(None)` when absent.
    ///
    /// # Errors
    ///
    /// The OS error of an unreadable file; [`SweepDemandDocument::parse`]'s.
    pub fn read(state_dir: &Path) -> Result<Option<SweepDemandDocument>, StreamError> {
        match std::fs::read(sweep_demand_path(state_dir)) {
            Ok(bytes) => SweepDemandDocument::parse(&bytes).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(demand_error(format!(
                "{}: {error}",
                sweep_demand_path(state_dir).display()
            ))),
        }
    }

    /// Writes the document by temp file, sync and rename (as `ui_demand.v1`).
    ///
    /// # Errors
    ///
    /// The OS error from creating, writing, syncing or renaming.
    pub fn write(&self, state_dir: &Path) -> io::Result<()> {
        use std::io::Write;
        let path = sweep_demand_path(state_dir);
        let staging = state_dir.join(format!(".{SWEEP_DEMAND_FILE}.tmp-{}", std::process::id()));
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        {
            let mut file = std::fs::File::create(&staging)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        // A reader holding the file open for a moment makes the rename fail on
        // Windows; the next renewal writes again, so a short retry is enough.
        let mut last = None;
        for attempt in 0..3_u64 {
            match std::fs::rename(&staging, &path) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    last = Some(error);
                    std::thread::sleep(Duration::from_millis(20 * (attempt + 1)));
                }
            }
        }
        let _ = std::fs::remove_file(&staging);
        Err(last.unwrap_or_else(|| io::Error::other("rename failed")))
    }

    /// The markets to sweep at `now_ns` (none once the lease ran out), each
    /// with its valid instruments resolved to a call target, and the entries
    /// refused with why. `us_venues` answers a US symbol the surface left
    /// without a venue.
    pub fn plan(
        &self,
        now_ns: i64,
        us_venues: &BTreeMap<String, UsVenue>,
    ) -> (Vec<MarketPlan>, Vec<String>) {
        let mut refused = Vec::new();
        if self.expires_at_ns <= now_ns {
            return (Vec::new(), refused);
        }
        let mut plans = Vec::new();
        for part in &self.markets {
            let mut indices = Vec::new();
            for code in &part.indices {
                let code = code.trim();
                if part.market == MarketId::Kr
                    && code.len() == 4
                    && code.bytes().all(|b| b.is_ascii_digit())
                {
                    indices.push(code.to_string());
                } else {
                    refused.push(format!(
                        "{}: index {code:?} is not a KIS industry code",
                        part.market.code()
                    ));
                }
            }
            let mut targets = Vec::new();
            for instrument in &part.instruments {
                let symbol = instrument.symbol.trim().to_ascii_uppercase();
                if !valid_symbol(part.market, &symbol) {
                    refused.push(format!(
                        "{}:{symbol}: not a {} ticker",
                        part.market.code(),
                        part.market.code()
                    ));
                    continue;
                }
                match part.market {
                    MarketId::Kr => {
                        if is_krx_short_code(&symbol) {
                            targets.push(Target {
                                symbol,
                                venue: None,
                            });
                        }
                    }
                    MarketId::Us => {
                        let venue = match &instrument.venue {
                            Some(raw) => UsVenue::parse(raw).ok(),
                            None => us_venues.get(&symbol).copied(),
                        };
                        match venue {
                            Some(venue) => targets.push(Target {
                                symbol,
                                venue: Some(venue),
                            }),
                            None => refused.push(format!("US:{symbol}: no listing venue")),
                        }
                    }
                }
            }
            plans.push(MarketPlan {
                market: part.market,
                cadence_ns: i64::from(part.cadence_s.max(MIN_CADENCE_S)) * 1_000_000_000,
                indices,
                targets,
            });
        }
        (plans, refused)
    }
}

/// One instrument as the sweep calls it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// KR code or US ticker.
    pub symbol: String,
    /// US venue.
    pub venue: Option<UsVenue>,
}

/// One market's sweep, resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketPlan {
    /// Market.
    pub market: MarketId,
    /// Nanoseconds between cycle starts.
    pub cadence_ns: i64,
    /// KR industry codes.
    pub indices: Vec<String>,
    /// Instruments.
    pub targets: Vec<Target>,
}

// ── answers ──────────────────────────────────────────────────────────────────

/// One instrument's latest price as KIS stated it (no computation: the change
/// rate is KIS's own, carried in basis points).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StockQuote {
    /// KR code or US ticker.
    pub code: String,
    /// Price at `price_scale`.
    pub price: Option<i64>,
    /// Decimal places of `price` and `prev_close`.
    pub price_scale: u8,
    /// The previous session's close.
    pub prev_close: Option<i64>,
    /// KIS's change rate against the previous close, basis points.
    pub change_bp: Option<i64>,
    /// The day's cumulative volume.
    pub volume: Option<i64>,
    /// The day's cumulative traded value, KR won.
    pub turnover: Option<i64>,
    /// Response fields that were absent or not a number, by name.
    pub missing: Vec<&'static str>,
}

/// One KR industry index as KIS stated it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IndexQuote {
    /// KIS industry code.
    pub code: String,
    /// Index value at [`INDEX_SCALE`].
    pub value: Option<i64>,
    /// KIS's change rate, basis points.
    pub change_bp: Option<i64>,
    /// Advancing issues.
    pub adv: Option<i64>,
    /// Declining issues.
    pub dec: Option<i64>,
    /// Unchanged issues.
    pub unch: Option<i64>,
    /// Issues at the upper limit.
    pub limit_up: Option<i64>,
    /// Issues at the lower limit.
    pub limit_down: Option<i64>,
    /// Response fields that were absent or not a number, by name.
    pub missing: Vec<&'static str>,
}

fn text(row: &Value, key: &str) -> Option<String> {
    match row.get(key)? {
        Value::String(text) => {
            let text = text.trim().replace(',', "");
            (!text.is_empty()).then_some(text)
        }
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// A field at `scale`, or its name pushed to `missing`.
fn field(
    row: &Value,
    key: &'static str,
    scale: u8,
    missing: &mut Vec<&'static str>,
) -> Option<i64> {
    let value = text(row, key).and_then(|raw| decimal_at(&raw, scale));
    if value.is_none() {
        missing.push(key);
    }
    value
}

fn single(body: &Value, key: &str) -> Option<Value> {
    match body.get(key)? {
        Value::Array(rows) => rows.first().cloned(),
        object @ Value::Object(_) => Some(object.clone()),
        _ => None,
    }
}

/// The rows of one `FHKST11300006` answer, keyed by the code each row names
/// (`inter_shrn_iscd`); a row naming no code, or a code not asked, is dropped.
pub fn kr_multi_quotes(body: &Value, asked: &[String]) -> Vec<StockQuote> {
    let rows = match body.get("output") {
        Some(Value::Array(rows)) => rows.as_slice(),
        _ => &[],
    };
    let mut out = Vec::new();
    for row in rows {
        let Some(code) = text(row, "inter_shrn_iscd") else {
            continue;
        };
        if !asked.contains(&code) || out.iter().any(|q: &StockQuote| q.code == code) {
            continue;
        }
        let mut missing = Vec::new();
        let price = field(row, "inter2_prpr", KR_PRICE_SCALE, &mut missing).filter(|p| *p > 0);
        let prev_close =
            field(row, "inter2_prdy_clpr", KR_PRICE_SCALE, &mut missing).filter(|p| *p > 0);
        let change_bp = field(row, "prdy_ctrt", 2, &mut missing);
        let volume = field(row, "acml_vol", 0, &mut missing).filter(|v| *v >= 0);
        let turnover = field(row, "acml_tr_pbmn", 0, &mut missing).filter(|v| *v >= 0);
        out.push(StockQuote {
            code,
            price,
            price_scale: KR_PRICE_SCALE,
            prev_close,
            change_bp,
            volume,
            turnover,
            missing,
        });
    }
    out
}

/// One `FHPUP02100000` answer for `code`; `None` when it carries no output.
pub fn kr_index_quote(body: &Value, code: &str) -> Option<IndexQuote> {
    let row = single(body, "output")?;
    let mut missing = Vec::new();
    let value = field(&row, "bstp_nmix_prpr", INDEX_SCALE, &mut missing).filter(|v| *v > 0);
    let change_bp = field(&row, "bstp_nmix_prdy_ctrt", 2, &mut missing);
    let mut count = |key: &'static str| field(&row, key, 0, &mut missing).filter(|v| *v >= 0);
    let adv = count("ascn_issu_cnt");
    let dec = count("down_issu_cnt");
    let unch = count("stnr_issu_cnt");
    let limit_up = count("uplm_issu_cnt");
    let limit_down = count("lslm_issu_cnt");
    Some(IndexQuote {
        code: code.to_string(),
        value,
        change_bp,
        adv,
        dec,
        unch,
        limit_up,
        limit_down,
        missing,
    })
}

/// One `HHDFS00000300` answer for `symbol` at `venue`. `None` unless the
/// answer echoes the request (`rsym` = `D` + venue + KIS ticker): a wrong venue
/// answers `rt_cd = 0` with blank fields (`kis_us_realtime.py`), which is no
/// quote.
pub fn us_price_quote(body: &Value, symbol: &str, venue: UsVenue) -> Option<StockQuote> {
    let row = single(body, "output")?;
    let expected = format!("D{}{}", venue.realtime_code(), to_kis_us(symbol));
    if text(&row, "rsym").as_deref() != Some(expected.as_str()) {
        return None;
    }
    let mut missing = Vec::new();
    let price = field(&row, "last", US_PRICE_SCALE, &mut missing).filter(|p| *p > 0);
    let prev_close = field(&row, "base", US_PRICE_SCALE, &mut missing).filter(|p| *p > 0);
    let change_bp = field(&row, "rate", 2, &mut missing);
    let volume = field(&row, "tvol", 0, &mut missing).filter(|v| *v >= 0);
    Some(StockQuote {
        code: symbol.to_string(),
        price,
        price_scale: US_PRICE_SCALE,
        prev_close,
        change_bp,
        volume,
        turnover: None,
        missing,
    })
}

// ── store ────────────────────────────────────────────────────────────────────

/// The schema (both sides apply it idempotently; the writer creates it).
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'live_sweep.v1');
CREATE TABLE IF NOT EXISTS cycle (
  id INTEGER PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  tier TEXT NOT NULL CHECK (tier IN ('INDEX', 'STOCK')),
  started_ns INTEGER NOT NULL,
  finished_ns INTEGER NOT NULL,
  asked INTEGER NOT NULL,
  answered INTEGER NOT NULL,
  failed INTEGER NOT NULL,
  rate_limited INTEGER NOT NULL,
  quiet INTEGER NOT NULL CHECK (quiet IN (0, 1)),
  basis TEXT NOT NULL,
  note TEXT
) STRICT;
CREATE TABLE IF NOT EXISTS stock_latest (
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  code TEXT NOT NULL,
  cycle_id INTEGER NOT NULL,
  received_ns INTEGER NOT NULL,
  price_scale INTEGER NOT NULL,
  price INTEGER,
  prev_close INTEGER,
  change_bp INTEGER,
  volume INTEGER,
  turnover INTEGER,
  missing TEXT NOT NULL,
  PRIMARY KEY (market, code)
) STRICT;
CREATE TABLE IF NOT EXISTS index_minute (
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  code TEXT NOT NULL,
  minute_ns INTEGER NOT NULL,
  cycle_id INTEGER NOT NULL,
  received_ns INTEGER NOT NULL,
  value INTEGER,
  change_bp INTEGER,
  adv INTEGER,
  dec INTEGER,
  unch INTEGER,
  limit_up INTEGER,
  limit_down INTEGER,
  missing TEXT NOT NULL,
  PRIMARY KEY (market, code, minute_ns)
) STRICT;
";

/// Where the store lives.
pub fn sweep_store_path(state_dir: &Path) -> PathBuf {
    state_dir.join(SWEEP_STORE_FILE)
}

fn store_error(reason: impl std::fmt::Display) -> StreamError {
    StreamError::Config {
        field: "sweep store",
        reason: reason.to_string(),
    }
}

/// Which tier a cycle row is.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SweepTier {
    /// KR industry indices.
    Index,
    /// Instruments.
    Stock,
}

impl SweepTier {
    /// The stored code.
    pub const fn code(self) -> &'static str {
        match self {
            SweepTier::Index => "INDEX",
            SweepTier::Stock => "STOCK",
        }
    }

    fn parse(code: &str) -> Option<SweepTier> {
        match code {
            "INDEX" => Some(SweepTier::Index),
            "STOCK" => Some(SweepTier::Stock),
            _ => None,
        }
    }
}

/// One tier of one cycle, as run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CycleRecord {
    /// Row id (assigned by the store; 0 before it).
    pub id: i64,
    /// Market.
    pub market: MarketId,
    /// Tier.
    pub tier: SweepTier,
    /// First call sent.
    pub started_ns: i64,
    /// Last answer received.
    pub finished_ns: i64,
    /// Instruments or codes asked.
    pub asked: u32,
    /// Answered with a row.
    pub answered: u32,
    /// Calls that failed.
    pub failed: u32,
    /// Rate refusals (`EGW00201`) met during the tier.
    pub rate_limited: u32,
    /// Ran inside a quiet window.
    pub quiet: bool,
    /// The demand's basis sentence.
    pub basis: String,
    /// Why something was skipped or refused, if anything was.
    pub note: Option<String>,
}

fn missing_text(missing: &[&'static str]) -> String {
    missing.join(",")
}

/// The writer (the collector's sweep).
pub struct SweepStore {
    connection: Connection,
    last_prune_ns: Option<i64>,
}

impl std::fmt::Debug for SweepStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SweepStore").finish_non_exhaustive()
    }
}

impl SweepStore {
    /// Opens (creating) `<state-dir>/live_sweep.v1.sqlite`.
    ///
    /// # Errors
    ///
    /// The file cannot be opened or its schema applied.
    pub fn open(state_dir: &Path) -> Result<SweepStore, StreamError> {
        let path = sweep_store_path(state_dir);
        let connection = Connection::open(&path).map_err(store_error)?;
        connection.busy_timeout(BUSY_TIMEOUT).map_err(store_error)?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(store_error)?;
        // A cache: losing the last write on a power cut costs one cycle.
        connection
            .pragma_update(None, "synchronous", "NORMAL")
            .map_err(store_error)?;
        connection.execute_batch(DDL).map_err(store_error)?;
        let schema: String = connection
            .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
                row.get(0)
            })
            .map_err(store_error)?;
        if schema != SWEEP_STORE_SCHEMA {
            return Err(store_error(format!(
                "{} is {schema}, not {SWEEP_STORE_SCHEMA}",
                path.display()
            )));
        }
        Ok(SweepStore {
            connection,
            last_prune_ns: None,
        })
    }

    /// One tier's write: the cycle row and its answers, in one transaction.
    /// Returns the cycle's id.
    ///
    /// # Errors
    ///
    /// The transaction's.
    pub fn write(
        &mut self,
        cycle: &CycleRecord,
        stocks: &[(StockQuote, i64)],
        indices: &[(IndexQuote, i64)],
    ) -> Result<i64, StreamError> {
        let market = cycle.market.code();
        let tx = self.connection.transaction().map_err(store_error)?;
        tx.execute(
            "INSERT INTO cycle (market, tier, started_ns, finished_ns, asked, answered, failed, \
             rate_limited, quiet, basis, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                market,
                cycle.tier.code(),
                cycle.started_ns,
                cycle.finished_ns,
                cycle.asked,
                cycle.answered,
                cycle.failed,
                cycle.rate_limited,
                i64::from(cycle.quiet),
                cycle.basis,
                cycle.note,
            ],
        )
        .map_err(store_error)?;
        let id = tx.last_insert_rowid();
        for (quote, received_ns) in stocks {
            tx.execute(
                "INSERT INTO stock_latest (market, code, cycle_id, received_ns, price_scale, price, \
                 prev_close, change_bp, volume, turnover, missing) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                 ON CONFLICT (market, code) DO UPDATE SET cycle_id = excluded.cycle_id, \
                 received_ns = excluded.received_ns, price_scale = excluded.price_scale, \
                 price = excluded.price, prev_close = excluded.prev_close, \
                 change_bp = excluded.change_bp, volume = excluded.volume, \
                 turnover = excluded.turnover, missing = excluded.missing",
                params![
                    market,
                    quote.code,
                    id,
                    received_ns,
                    i64::from(quote.price_scale),
                    quote.price,
                    quote.prev_close,
                    quote.change_bp,
                    quote.volume,
                    quote.turnover,
                    missing_text(&quote.missing),
                ],
            )
            .map_err(store_error)?;
        }
        for (quote, received_ns) in indices {
            let minute_ns = received_ns - received_ns.rem_euclid(MINUTE_NS);
            tx.execute(
                "INSERT OR REPLACE INTO index_minute (market, code, minute_ns, cycle_id, received_ns, \
                 value, change_bp, adv, dec, unch, limit_up, limit_down, missing) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    market,
                    quote.code,
                    minute_ns,
                    id,
                    received_ns,
                    quote.value,
                    quote.change_bp,
                    quote.adv,
                    quote.dec,
                    quote.unch,
                    quote.limit_up,
                    quote.limit_down,
                    missing_text(&quote.missing),
                ],
            )
            .map_err(store_error)?;
        }
        tx.commit().map_err(store_error)?;
        Ok(id)
    }

    /// Deletes index minutes older than [`INDEX_KEEP_NS`] and cycle rows older
    /// than the same, at most once an hour unless `force`.
    ///
    /// # Errors
    ///
    /// The statements'.
    pub fn prune(&mut self, now_ns: i64, force: bool) -> Result<usize, StreamError> {
        const EVERY_NS: i64 = 3_600 * 1_000_000_000;
        if !force && self.last_prune_ns.is_some_and(|at| now_ns - at < EVERY_NS) {
            return Ok(0);
        }
        let cutoff = now_ns - INDEX_KEEP_NS;
        let tx = self.connection.transaction().map_err(store_error)?;
        let minutes = tx
            .execute(
                "DELETE FROM index_minute WHERE minute_ns < ?1",
                params![cutoff],
            )
            .map_err(store_error)?;
        let cycles = tx
            .execute("DELETE FROM cycle WHERE finished_ns < ?1", params![cutoff])
            .map_err(store_error)?;
        tx.commit().map_err(store_error)?;
        self.last_prune_ns = Some(now_ns);
        Ok(minutes + cycles)
    }
}

/// A stored stock row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StoredStock {
    /// The quote.
    #[serde(flatten)]
    pub quote: StoredQuote,
    /// The cycle that wrote it.
    pub cycle_id: i64,
    /// When its answer arrived.
    pub received_ns: i64,
}

/// A stock quote as read back (field names owned).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StoredQuote {
    /// Code.
    pub code: String,
    /// Price at `price_scale`.
    pub price: Option<i64>,
    /// Decimal places.
    pub price_scale: u8,
    /// Previous close.
    pub prev_close: Option<i64>,
    /// KIS change rate, bp.
    pub change_bp: Option<i64>,
    /// Volume.
    pub volume: Option<i64>,
    /// Traded value.
    pub turnover: Option<i64>,
    /// Missing fields.
    pub missing: Vec<String>,
}

/// A stored index minute.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StoredIndex {
    /// Code.
    pub code: String,
    /// Minute label (start), Unix ns.
    pub minute_ns: i64,
    /// When the answer arrived.
    pub received_ns: i64,
    /// Value at [`INDEX_SCALE`].
    pub value: Option<i64>,
    /// KIS change rate, bp.
    pub change_bp: Option<i64>,
    /// Advancing issues.
    pub adv: Option<i64>,
    /// Declining issues.
    pub dec: Option<i64>,
    /// Unchanged issues.
    pub unch: Option<i64>,
    /// At the upper limit.
    pub limit_up: Option<i64>,
    /// At the lower limit.
    pub limit_down: Option<i64>,
    /// Missing fields.
    pub missing: Vec<String>,
}

fn split_missing(text: String) -> Vec<String> {
    text.split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// A reader (the surface).
pub struct SweepReader {
    connection: Connection,
}

impl std::fmt::Debug for SweepReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SweepReader").finish_non_exhaustive()
    }
}

impl SweepReader {
    /// Opens the store below `state_dir` read-only; `Ok(None)` when absent.
    ///
    /// # Errors
    ///
    /// A file that exists and cannot be opened, or is another schema.
    pub fn open(state_dir: &Path) -> Result<Option<SweepReader>, StreamError> {
        let path = sweep_store_path(state_dir);
        if !path.is_file() {
            return Ok(None);
        }
        let connection = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(store_error)?;
        connection.busy_timeout(BUSY_TIMEOUT).map_err(store_error)?;
        let schema: Option<String> = connection
            .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(store_error)?;
        if schema.as_deref() != Some(SWEEP_STORE_SCHEMA) {
            return Err(store_error(format!(
                "{} is {schema:?}, not {SWEEP_STORE_SCHEMA}",
                path.display()
            )));
        }
        Ok(Some(SweepReader { connection }))
    }

    /// The newest cycle id (0 when none): a reader rebuilds only when it moved.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn generation(&self) -> Result<i64, StreamError> {
        self.connection
            .query_row("SELECT COALESCE(MAX(id), 0) FROM cycle", [], |row| {
                row.get(0)
            })
            .map_err(store_error)
    }

    /// The newest cycle row of `market` and `tier`.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn last_cycle(
        &self,
        market: MarketId,
        tier: SweepTier,
    ) -> Result<Option<CycleRecord>, StreamError> {
        self.connection
            .query_row(
                "SELECT id, started_ns, finished_ns, asked, answered, failed, rate_limited, quiet, \
                 basis, note, tier FROM cycle WHERE market = ?1 AND tier = ?2 ORDER BY id DESC LIMIT 1",
                params![market.code(), tier.code()],
                |row| {
                    let tier_code: String = row.get(10)?;
                    Ok(CycleRecord {
                        id: row.get(0)?,
                        market,
                        tier: SweepTier::parse(&tier_code).unwrap_or(tier),
                        started_ns: row.get(1)?,
                        finished_ns: row.get(2)?,
                        asked: row.get(3)?,
                        answered: row.get(4)?,
                        failed: row.get(5)?,
                        rate_limited: row.get(6)?,
                        quiet: row.get::<_, i64>(7)? != 0,
                        basis: row.get(8)?,
                        note: row.get(9)?,
                    })
                },
            )
            .optional()
            .map_err(store_error)
    }

    /// Every stored stock row of `market`.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn stocks(&self, market: MarketId) -> Result<Vec<StoredStock>, StreamError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT code, price, price_scale, prev_close, change_bp, volume, turnover, missing, \
                 cycle_id, received_ns FROM stock_latest WHERE market = ?1 ORDER BY code",
            )
            .map_err(store_error)?;
        let rows = statement
            .query_map(params![market.code()], |row| {
                let scale: i64 = row.get(2)?;
                Ok(StoredStock {
                    quote: StoredQuote {
                        code: row.get(0)?,
                        price: row.get(1)?,
                        price_scale: u8::try_from(scale)
                            .map_err(|_| rusqlite::Error::InvalidQuery)?,
                        prev_close: row.get(3)?,
                        change_bp: row.get(4)?,
                        volume: row.get(5)?,
                        turnover: row.get(6)?,
                        missing: split_missing(row.get(7)?),
                    },
                    cycle_id: row.get(8)?,
                    received_ns: row.get(9)?,
                })
            })
            .map_err(store_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(store_error)
    }

    /// How many index minutes of `market` the store holds and the newest one's label (`None` =
    /// none): a reader that kept a read knows from these, with the market's newest cycles, that
    /// pruning took none of its minutes, and reads the latest day from a day before the newest.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn index_minutes_of(&self, market: MarketId) -> Result<(i64, Option<i64>), StreamError> {
        self.connection
            .query_row(
                "SELECT COUNT(*), MAX(minute_ns) FROM index_minute WHERE market = ?1",
                params![market.code()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(store_error)
    }

    /// Index minutes of `market` from `since_ns` on, oldest first.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn indices(
        &self,
        market: MarketId,
        since_ns: i64,
    ) -> Result<Vec<StoredIndex>, StreamError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT code, minute_ns, received_ns, value, change_bp, adv, dec, unch, limit_up, \
                 limit_down, missing FROM index_minute WHERE market = ?1 AND minute_ns >= ?2 \
                 ORDER BY minute_ns, code",
            )
            .map_err(store_error)?;
        let rows = statement
            .query_map(params![market.code(), since_ns], |row| {
                Ok(StoredIndex {
                    code: row.get(0)?,
                    minute_ns: row.get(1)?,
                    received_ns: row.get(2)?,
                    value: row.get(3)?,
                    change_bp: row.get(4)?,
                    adv: row.get(5)?,
                    dec: row.get(6)?,
                    unch: row.get(7)?,
                    limit_up: row.get(8)?,
                    limit_down: row.get(9)?,
                    missing: split_missing(row.get(10)?),
                })
            })
            .map_err(store_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(store_error)
    }
}

// ── quiet windows ────────────────────────────────────────────────────────────

/// A daily stretch of host-clock (KST) minutes during which the stock tier
/// thins out, so the sweep does not stack on a data job spending the same key.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QuietWindow {
    /// First minute of day, KST, inclusive.
    pub from_min: u16,
    /// Last minute of day, KST, inclusive.
    pub to_min: u16,
}

const fn hm(hour: u16, minute: u16) -> u16 {
    hour * 60 + minute
}

/// The default windows (`docs/research/2026-10-12-briefing-split-atlas-memo.md` §9):
/// the KR morning chain, the four intraday investor-flow runs and the KR company
/// analysis; the US company analysis at 01:30.
pub const DEFAULT_QUIET: [QuietWindow; 7] = [
    QuietWindow {
        from_min: hm(9, 19),
        to_min: hm(9, 25),
    },
    QuietWindow {
        from_min: hm(9, 39),
        to_min: hm(9, 45),
    },
    QuietWindow {
        from_min: hm(11, 29),
        to_min: hm(11, 35),
    },
    QuietWindow {
        from_min: hm(12, 9),
        to_min: hm(12, 14),
    },
    QuietWindow {
        from_min: hm(13, 29),
        to_min: hm(13, 35),
    },
    QuietWindow {
        from_min: hm(14, 39),
        to_min: hm(14, 45),
    },
    QuietWindow {
        from_min: hm(1, 29),
        to_min: hm(2, 15),
    },
];

/// Parses `HH:MM-HH:MM[,…]` (KST). An empty string is no window.
///
/// # Errors
///
/// [`StreamError::Config`] naming the part that does not read.
pub fn parse_quiet(raw: &str) -> Result<Vec<QuietWindow>, StreamError> {
    let bad = |part: &str| StreamError::Config {
        field: "--sweep-quiet",
        reason: format!("{part:?} is not HH:MM-HH:MM"),
    };
    let minute = |text: &str| -> Option<u16> {
        let (h, m) = text.trim().split_once(':')?;
        let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
        (h < 24 && m < 60).then_some(hm(h, m))
    };
    let mut out = Vec::new();
    for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (from, to) = part.split_once('-').ok_or_else(|| bad(part))?;
        let (from_min, to_min) = (
            minute(from).ok_or_else(|| bad(part))?,
            minute(to).ok_or_else(|| bad(part))?,
        );
        out.push(QuietWindow { from_min, to_min });
    }
    Ok(out)
}

/// Whether `now_ns` falls in a window (KST minute of day; a window may wrap midnight).
pub fn is_quiet(windows: &[QuietWindow], now_ns: i64) -> bool {
    let local = local_datetime(now_ns, chrono_tz::Asia::Seoul);
    let minute = {
        use chrono::Timelike;
        u16::try_from(local.hour() * 60 + local.minute()).unwrap_or(0)
    };
    windows.iter().any(|w| {
        if w.from_min <= w.to_min {
            minute >= w.from_min && minute <= w.to_min
        } else {
            minute >= w.from_min || minute <= w.to_min
        }
    })
}

// ── the loop ─────────────────────────────────────────────────────────────────

/// How the sweep runs.
#[derive(Clone, Debug)]
pub struct SweepConfig {
    /// State directory (demand in, store out).
    pub state_dir: PathBuf,
    /// Markets this collector serves.
    pub markets: Vec<MarketId>,
    /// The collector's US venue table.
    pub us_venues: BTreeMap<String, UsVenue>,
    /// Trading days and hours.
    pub calendars: LiveCalendars,
    /// Quiet windows (KST).
    pub quiet: Vec<QuietWindow>,
}

/// One market's standing, for the collector's health.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SweepMarketView {
    /// Market code.
    pub market: String,
    /// Swept now (the session runs and the lease holds).
    pub active: bool,
    /// Index codes and instruments in the demand.
    pub indices: usize,
    /// Instruments in the demand.
    pub instruments: usize,
    /// Cycles run since start.
    pub cycles: u64,
    /// The last tier rows written.
    pub last: Vec<CycleRecord>,
}

/// The sweep's standing, for the collector's health.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SweepView {
    /// `IDLE` (no demand / no session), `SWEEPING`, `FAILING`.
    pub state: String,
    /// Demand lease end, Unix ns.
    pub demand_expires_at_ns: Option<i64>,
    /// Demand entries refused, with why (first few).
    pub refused: Vec<String>,
    /// Per market.
    pub markets: Vec<SweepMarketView>,
    /// Rate refusals met since start.
    pub rate_limited: u64,
    /// The last error, if the last cycle failed to write.
    pub fault: Option<String>,
}

/// Whether `market` is in its regular session at `now_ns`, past its first
/// minute.
pub fn sweep_session_open(calendars: &LiveCalendars, market: MarketId, now_ns: i64) -> bool {
    let (session, trade_date) = calendars.clock(market, now_ns);
    if session != Some(DisplaySession::Regular) {
        return false;
    }
    let minute = local_minute(now_ns, market_tz(market));
    calendars
        .hours(market, trade_date)
        .is_some_and(|hours| minute > hours.regular_open)
}

fn rate_refusals<A: QuoteApi>(api: &A) -> u64 {
    api.stats().rate_limited
}

/// Runs one tier of one market's cycle against `api` and writes it.
///
/// # Errors
///
/// The store's write error; a failed call is counted, not raised.
pub async fn run_tier<A: QuoteApi>(
    api: &mut A,
    store: &mut SweepStore,
    plan: &MarketPlan,
    tier: SweepTier,
    quiet: bool,
    basis: &str,
) -> Result<CycleRecord, StreamError> {
    let started_ns = api.now_ns()?;
    let refusals_before = rate_refusals(api);
    let mut stocks = Vec::new();
    let mut indices = Vec::new();
    let (mut asked, mut answered, mut failed) = (0_u32, 0_u32, 0_u32);
    let mut notes: Vec<String> = Vec::new();
    match (tier, plan.market) {
        (SweepTier::Index, _) => {
            for code in &plan.indices {
                asked += 1;
                match api
                    .get(
                        KR_INDEX_PATH,
                        KR_INDEX_TR,
                        &[("FID_COND_MRKT_DIV_CODE", "U"), ("FID_INPUT_ISCD", code)],
                    )
                    .await
                {
                    Ok(body) => match kr_index_quote(&body, code) {
                        Some(quote) => {
                            answered += 1;
                            indices.push((quote, api.now_ns()?));
                        }
                        None => notes.push(format!("{code}: no output")),
                    },
                    Err(error) => {
                        failed += 1;
                        notes.push(format!("{code}: {error}"));
                    }
                }
            }
        }
        (SweepTier::Stock, MarketId::Kr) => {
            for chunk in plan.targets.chunks(KR_BULK_MAX) {
                let codes: Vec<String> = chunk.iter().map(|t| t.symbol.clone()).collect();
                asked += u32::try_from(codes.len()).unwrap_or(u32::MAX);
                let keys: Vec<(String, String)> = (1..=codes.len())
                    .map(|i| {
                        (
                            format!("FID_COND_MRKT_DIV_CODE_{i}"),
                            format!("FID_INPUT_ISCD_{i}"),
                        )
                    })
                    .collect();
                let mut query: Vec<(&str, &str)> = Vec::with_capacity(codes.len() * 2);
                for ((division, iscd), code) in keys.iter().zip(&codes) {
                    query.push((division.as_str(), "J"));
                    query.push((iscd.as_str(), code.as_str()));
                }
                match api.get(KR_MULTI_PATH, KR_MULTI_TR, &query).await {
                    Ok(body) => {
                        let received = api.now_ns()?;
                        let quotes = kr_multi_quotes(&body, &codes);
                        answered += u32::try_from(quotes.len()).unwrap_or(u32::MAX);
                        stocks.extend(quotes.into_iter().map(|q| (q, received)));
                    }
                    Err(error) => {
                        failed += 1;
                        notes.push(format!("{}..: {error}", codes[0]));
                    }
                }
            }
        }
        (SweepTier::Stock, MarketId::Us) => {
            for target in &plan.targets {
                let Some(venue) = target.venue else {
                    continue;
                };
                asked += 1;
                let symb = to_kis_us(&target.symbol);
                match api
                    .get(
                        US_PRICE_PATH,
                        US_PRICE_TR,
                        &[
                            ("AUTH", ""),
                            ("EXCD", venue.realtime_code()),
                            ("SYMB", &symb),
                        ],
                    )
                    .await
                {
                    Ok(body) => match us_price_quote(&body, &target.symbol, venue) {
                        Some(quote) => {
                            answered += 1;
                            stocks.push((quote, api.now_ns()?));
                        }
                        None => notes.push(format!(
                            "{}: answer did not echo the request",
                            target.symbol
                        )),
                    },
                    Err(error) => {
                        failed += 1;
                        notes.push(format!("{}: {error}", target.symbol));
                    }
                }
            }
        }
    }
    let finished_ns = api.now_ns()?;
    let rate_limited =
        u32::try_from(rate_refusals(api).saturating_sub(refusals_before)).unwrap_or(u32::MAX);
    let note = (!notes.is_empty()).then(|| {
        let shown: Vec<&str> = notes.iter().take(5).map(String::as_str).collect();
        format!("{} ({} in all)", shown.join("; "), notes.len())
    });
    let mut cycle = CycleRecord {
        id: 0,
        market: plan.market,
        tier,
        started_ns,
        finished_ns,
        asked,
        answered,
        failed,
        rate_limited,
        quiet,
        basis: basis.to_string(),
        note,
    };
    cycle.id = store.write(&cycle, &stocks, &indices)?;
    Ok(cycle)
}

/// The sweep task: reads the demand, runs each market's cycle when due, writes
/// the store and publishes its standing, until `shutdown` turns true.
///
/// # Errors
///
/// The store cannot be opened. Later failures are published, not raised.
pub async fn run<A: QuoteApi + Send>(
    mut api: A,
    config: SweepConfig,
    view_tx: watch::Sender<SweepView>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let mut store = SweepStore::open(&config.state_dir)?;
    let mut next_due: BTreeMap<&'static str, i64> = BTreeMap::new();
    let mut cycles: BTreeMap<&'static str, u64> = BTreeMap::new();
    let mut last: BTreeMap<&'static str, Vec<CycleRecord>> = BTreeMap::new();
    let mut ticker = tokio::time::interval(SWEEP_TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
        if *shutdown.borrow() {
            break;
        }
        let now = api.now_ns()?;
        let mut view = SweepView {
            state: "IDLE".to_string(),
            ..SweepView::default()
        };
        let demand = match SweepDemandDocument::read(&config.state_dir) {
            Ok(demand) => demand,
            Err(error) => {
                view.fault = Some(error.to_string());
                None
            }
        };
        let (plans, refused) = demand
            .as_ref()
            .map(|d| d.plan(now, &config.us_venues))
            .unwrap_or_default();
        view.demand_expires_at_ns = demand.as_ref().map(|d| d.expires_at_ns);
        view.refused = refused.into_iter().take(8).collect();
        let quiet = is_quiet(&config.quiet, now);
        for plan in plans.iter().filter(|p| config.markets.contains(&p.market)) {
            let key = plan.market.code();
            let basis = demand
                .as_ref()
                .and_then(|d| d.markets.iter().find(|m| m.market == plan.market))
                .map_or_else(String::new, |m| m.basis.clone());
            let open = sweep_session_open(&config.calendars, plan.market, now);
            if open && next_due.get(key).is_none_or(|due| now >= *due) {
                next_due.insert(key, now + plan.cadence_ns);
                let count = cycles.entry(key).or_insert(0);
                let index = *count;
                *count += 1;
                let mut written = Vec::new();
                let mut tiers = Vec::new();
                if !plan.indices.is_empty() {
                    tiers.push(SweepTier::Index);
                }
                if !plan.targets.is_empty() && (!quiet || index.is_multiple_of(QUIET_EVERY)) {
                    tiers.push(SweepTier::Stock);
                }
                for tier in tiers {
                    if *shutdown.borrow() {
                        break;
                    }
                    match run_tier(&mut api, &mut store, plan, tier, quiet, &basis).await {
                        Ok(cycle) => written.push(cycle),
                        Err(error) => {
                            view.fault = Some(error.to_string());
                            view.state = "FAILING".to_string();
                        }
                    }
                }
                if !written.is_empty() {
                    last.insert(key, written);
                }
                let _ = store.prune(api.now_ns()?, false);
            }
            if view.state != "FAILING" && open {
                view.state = "SWEEPING".to_string();
            }
            view.markets.push(SweepMarketView {
                market: key.to_string(),
                active: open,
                indices: plan.indices.len(),
                instruments: plan.targets.len(),
                cycles: cycles.get(key).copied().unwrap_or(0),
                last: last.get(key).cloned().unwrap_or_default(),
            });
        }
        view.rate_limited = rate_refusals(&api);
        view_tx.send_replace(view);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_multi_price_answer_keeps_the_asked_codes_as_stated() {
        let body = json!({"rt_cd": "0", "output": [
            {"inter_shrn_iscd": "005930", "inter2_prpr": "61,200", "inter2_prdy_clpr": "60000",
             "prdy_ctrt": "2.00", "acml_vol": "1234", "acml_tr_pbmn": "75000000"},
            {"inter_shrn_iscd": "000660", "inter2_prpr": "", "prdy_ctrt": "-1.25"},
            {"inter_shrn_iscd": "999999", "inter2_prpr": "1"}
        ]});
        let asked = vec!["005930".to_string(), "000660".to_string()];
        let quotes = kr_multi_quotes(&body, &asked);
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0].price, Some(61_200));
        assert_eq!(quotes[0].change_bp, Some(200));
        assert!(quotes[0].missing.is_empty());
        assert_eq!(quotes[1].price, None);
        assert_eq!(quotes[1].change_bp, Some(-125));
        assert!(quotes[1].missing.contains(&"inter2_prpr"));
        assert!(quotes[1].missing.contains(&"acml_vol"));
    }

    #[test]
    fn an_index_answer_carries_the_counts_or_names_what_is_missing() {
        let body = json!({"rt_cd": "0", "output": {"bstp_nmix_prpr": "2587.35",
            "bstp_nmix_prdy_ctrt": "-0.42", "ascn_issu_cnt": "120", "down_issu_cnt": "300",
            "stnr_issu_cnt": "15", "uplm_issu_cnt": "1"}});
        let quote = kr_index_quote(&body, "0013").expect("quote");
        assert_eq!(quote.value, Some(258_735));
        assert_eq!(quote.change_bp, Some(-42));
        assert_eq!(
            (quote.adv, quote.dec, quote.unch, quote.limit_up),
            (Some(120), Some(300), Some(15), Some(1))
        );
        assert_eq!(quote.limit_down, None);
        assert_eq!(quote.missing, vec!["lslm_issu_cnt"]);
    }

    #[test]
    fn a_us_answer_that_does_not_echo_the_request_is_no_quote() {
        let good = json!({"output": {"rsym": "DNASAAPL", "last": "250.1200", "base": "248.0000",
            "rate": "+0.85", "tvol": "1000"}});
        let quote = us_price_quote(&good, "AAPL", UsVenue::Nas).expect("quote");
        assert_eq!(quote.price, Some(2_501_200));
        assert_eq!(quote.change_bp, Some(85));
        let blank = json!({"output": {"rsym": "", "last": "", "rate": ""}});
        assert!(us_price_quote(&blank, "AAPL", UsVenue::Nys).is_none());
        let class = json!({"output": {"rsym": "DNYSBRK/B", "last": "480.0000", "base": "479", "rate": "0.21", "tvol": "1"}});
        assert!(us_price_quote(&class, "BRK.B", UsVenue::Nys).is_some());
    }

    #[test]
    fn the_demand_plans_valid_targets_and_says_why_others_are_refused() {
        let doc = SweepDemandDocument::new(
            1_000,
            "test",
            vec![
                SweepMarket {
                    market: MarketId::Kr,
                    cadence_s: 10,
                    indices: vec!["0013".into(), "13".into()],
                    instruments: vec![
                        SweepInstrument {
                            symbol: "005930".into(),
                            venue: None,
                        },
                        SweepInstrument {
                            symbol: "bad!".into(),
                            venue: None,
                        },
                    ],
                    basis: "atlas".into(),
                },
                SweepMarket {
                    market: MarketId::Us,
                    cadence_s: 90,
                    indices: vec![],
                    instruments: vec![
                        SweepInstrument {
                            symbol: "AAPL".into(),
                            venue: None,
                        },
                        SweepInstrument {
                            symbol: "XLK".into(),
                            venue: Some("AMS".into()),
                        },
                        SweepInstrument {
                            symbol: "ZZZZ".into(),
                            venue: None,
                        },
                    ],
                    basis: "시총 상위 240".into(),
                },
            ],
        );
        let bytes = serde_json::to_vec(&doc).expect("json");
        let doc = SweepDemandDocument::parse(&bytes).expect("parse");
        let venues = BTreeMap::from([("AAPL".to_string(), UsVenue::Nas)]);
        let (plans, refused) = doc.plan(2_000, &venues);
        assert_eq!(plans.len(), 2);
        assert_eq!(
            plans[0].cadence_ns,
            i64::from(MIN_CADENCE_S) * 1_000_000_000
        );
        assert_eq!(plans[0].indices, vec!["0013".to_string()]);
        assert_eq!(plans[0].targets.len(), 1);
        assert_eq!(plans[1].targets.len(), 2);
        assert_eq!(plans[1].targets[1].venue, Some(UsVenue::Ams));
        assert_eq!(refused.len(), 3, "{refused:?}");
        let (expired, _) = doc.plan(doc.expires_at_ns, &venues);
        assert!(expired.is_empty());
    }

    #[test]
    fn a_market_named_twice_is_refused() {
        let part = SweepMarket {
            market: MarketId::Kr,
            cadence_s: 60,
            indices: vec![],
            instruments: vec![],
            basis: String::new(),
        };
        let doc = SweepDemandDocument::new(1, "t", vec![part.clone(), part]);
        let bytes = serde_json::to_vec(&doc).expect("json");
        assert!(SweepDemandDocument::parse(&bytes).is_err());
    }

    #[test]
    fn quiet_windows_parse_and_wrap_midnight() {
        let windows = parse_quiet("09:39-09:45, 23:50-00:10").expect("parse");
        assert_eq!(windows.len(), 2);
        // 2026-10-12 09:40 KST = 00:40 UTC.
        let at = |h: i64, m: i64| (1_791_763_200 + h * 3_600 + m * 60) * 1_000_000_000;
        assert!(is_quiet(&windows, at(0, 40)));
        assert!(!is_quiet(&windows, at(0, 50)));
        // 00:05 KST = 15:05 UTC the day before.
        assert!(is_quiet(&windows, at(-9, 5)));
        assert!(parse_quiet("9-10").is_err());
        assert!(parse_quiet("").expect("empty").is_empty());
    }

    #[test]
    fn the_store_keeps_the_latest_stock_row_and_minute_rows() {
        let dir = std::env::temp_dir().join(format!("sweep-store-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut store = SweepStore::open(&dir).expect("open");
        let cycle = |id_hint: i64| CycleRecord {
            id: 0,
            market: MarketId::Kr,
            tier: SweepTier::Stock,
            started_ns: id_hint,
            finished_ns: id_hint + 1,
            asked: 1,
            answered: 1,
            failed: 0,
            rate_limited: 2,
            quiet: false,
            basis: "b".into(),
            note: None,
        };
        let quote = |price: i64| StockQuote {
            code: "005930".into(),
            price: Some(price),
            price_scale: 0,
            prev_close: Some(100),
            change_bp: Some(10),
            volume: None,
            turnover: None,
            missing: vec!["acml_vol"],
        };
        let index = IndexQuote {
            code: "0013".into(),
            value: Some(1),
            change_bp: None,
            adv: None,
            dec: None,
            unch: None,
            limit_up: None,
            limit_down: None,
            missing: vec![],
        };
        let first = store
            .write(
                &cycle(10),
                &[(quote(101), 61_000_000_000)],
                &[(index.clone(), 61_000_000_000)],
            )
            .expect("w1");
        let second = store
            .write(
                &cycle(20),
                &[(quote(102), 62_000_000_000)],
                &[(index, 125_000_000_000)],
            )
            .expect("w2");
        assert!(second > first);
        let reader = SweepReader::open(&dir).expect("open").expect("present");
        assert_eq!(reader.generation().expect("gen"), second);
        let stocks = reader.stocks(MarketId::Kr).expect("stocks");
        assert_eq!(stocks.len(), 1);
        assert_eq!(stocks[0].quote.price, Some(102));
        assert_eq!(stocks[0].quote.missing, vec!["acml_vol".to_string()]);
        let minutes = reader.indices(MarketId::Kr, 0).expect("indices");
        assert_eq!(
            minutes.iter().map(|m| m.minute_ns).collect::<Vec<_>>(),
            vec![60_000_000_000, 120_000_000_000]
        );
        let last = reader
            .last_cycle(MarketId::Kr, SweepTier::Stock)
            .expect("q")
            .expect("row");
        assert_eq!((last.id, last.rate_limited), (second, 2));
        drop(reader);
        drop(store);
        for name in [
            SWEEP_STORE_FILE,
            "live_sweep.v1.sqlite-wal",
            "live_sweep.v1.sqlite-shm",
        ] {
            let _ = std::fs::remove_file(dir.join(name));
        }
        let _ = std::fs::remove_dir(&dir);
    }
}
