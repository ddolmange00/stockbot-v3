//! The KIS industry indexes of the atlas KR sectors, polled over REST every minute of the regular
//! session — the `sector_index_snap` dataset (`sector_index_snap.v1`), what the runner's intraday
//! sector record rows read (SB-64, lead 46 2026-10-13: the KR sector heat's own source).
//!
//! ```text
//!  sector_index::run ── every SECTOR_INDEX_POLL_PERIOD ── FHPUP02100000 inquire-index-price,
//!     │  (the ranking poll's client: one pacer)             one KIS industry code a call
//!     ▼
//!  lake/canonical/sector_index_snap/market=KR/tf=S1/date=…/bucket=00 ◀── SectorIndexWriter (collector)
//!                                                                      │
//!  runner: stock_host composition `sector_index.rs` SectorIndexBook ── score record rows
//! ```
//!
//! # What is asked
//!
//! [`KR_SECTOR_INDEX_CODES`]: the 46 KIS industry codes the atlas KR sectors are
//! (`python/stockbot_io/universe/kr_sector_indexes.v1.json`, owner decision 12 2026-10-13 — a KR
//! name's `kis_sector_master` middle-class code is its board's industry index: KOSPI `00xx`,
//! KOSDAQ `10xx`), and the two board composites [`COMPOSITE_CODES`] the sector is read against.
//! 48 calls a sweep, a sweep a minute: 0.8 calls a second of the key's REST budget.
//!
//! # US
//!
//! The same poll in a US window (lead 46 2026-10-13: the sector heat reads the index in both
//! markets): [`US_SECTOR_INDEXES`] — the eleven Select Sector SPDRs, SPY and QQQ — on KIS
//! overseas price (`HHDFS00000300`, [`parse_us_index_answer`]): 13 calls a minute. A US row is the
//! ETF's ticker, the venue asked (`kis_code`), board `US`, `last` and `rate`; no member breadth.
//!
//! The live display sweep (`live::sweep`) asks the same TR for the desk, but it is a cache with no
//! point-in-time claim that the runner never reads; this poll is the record.
//!
//! # What a row says
//!
//! One row per answered call: `index_id` = `KRIDX<code>`, `board` from the code's first digit,
//! `index_value` = `bstp_nmix_prpr`, `day_change_pct` = `bstp_nmix_prdy_ctrt` and the members'
//! breadth today (`ascn_issu_cnt` · `down_issu_cnt` · `stnr_issu_cnt` · `uplm_issu_cnt` ·
//! `lslm_issu_cnt`) **verbatim** (trimmed, `None` when absent or blank — never a `0`). The
//! 2026-10-13 one-off probe (`scripts/ops/bin/oneoff-probe-sector-intraday.cmd`, lead 46 19:14
//! KST, `data/state/logs/probe_sector_intraday/20261013T101423Z.jsonl`) had every one of the 46
//! codes answer `rt_cd 0` with all seven fields; a code that answers without them is still a row
//! with those values `None`, which the reader names. A failed call writes no row.
//!
//! # Layout
//!
//! One partition per KR session, `market=KR/tf=S1/date=<D>/bucket=00` (the ranking poll's shape, so
//! the collector's lake GC keeps its generations bounded), each commit the whole day so far (a
//! snapshot generation, a published row never overwritten).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use serde::Serialize;
use serde_json::Value;
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::sector_index_snap_schema_v1;
pub use stock_lake::schema::{SECTOR_INDEX_SNAP_DATASET, SECTOR_INDEX_SNAP_V1};
use tokio::sync::{mpsc, watch};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::quotes::quotes_partition;
use crate::tape::{QuoteApi, TAPE_SOURCE_ID, TapeEvent, regular_hours};

/// The commit key of `sector_index_snap.v1`.
pub const SECTOR_INDEX_COMMIT_KEY: [&str; 3] = ["index_id", "ts_ns", "revision"];
/// Source of every row: the collector's REST.
pub const SECTOR_INDEX_SOURCE_ID: &str = TAPE_SOURCE_ID;
/// The interval between sweep starts (the ranking poll's minute).
pub const SECTOR_INDEX_POLL_PERIOD: Duration = Duration::from_secs(60);
/// The TR asked: KIS inquire-index-price, one industry code a call.
pub const SECTOR_INDEX_ENDPOINT: (&str, &str) = (
    "/uapi/domestic-stock/v1/quotations/inquire-index-price",
    "FHPUP02100000",
);
/// The id prefix of an industry index lane (`KRIDX<code>`, the lake's D1 lanes' too).
pub const SECTOR_INDEX_PREFIX: &str = "KRIDX";
/// The board composites the sectors are read against: KOSPI, KOSDAQ.
pub const COMPOSITE_CODES: [&str; 2] = ["0001", "1001"];
/// US (lead 46 2026-10-13: the sector heat on the index in both markets): the eleven Select
/// Sector SPDRs, SPY (the market basis the sector is read against) and QQQ, `(ticker, KIS venue)`
/// — `python/stockbot_io/universe/us_reference_etfs.v1.json` and `benchmarks.v1.json`.
pub const US_SECTOR_INDEXES: [(&str, &str); 13] = [
    ("SPY", "AMS"),
    ("QQQ", "NAS"),
    ("XLK", "AMS"),
    ("XLC", "AMS"),
    ("XLY", "AMS"),
    ("XLF", "AMS"),
    ("XLV", "AMS"),
    ("XLI", "AMS"),
    ("XLE", "AMS"),
    ("XLP", "AMS"),
    ("XLU", "AMS"),
    ("XLRE", "AMS"),
    ("XLB", "AMS"),
];
/// The KIS US venues a US row may name.
pub const US_VENUES: [&str; 3] = ["NAS", "NYS", "AMS"];
/// The US TR asked: KIS overseas price, one symbol a call.
pub const US_INDEX_ENDPOINT: (&str, &str) =
    ("/uapi/overseas-price/v1/quotations/price", "HHDFS00000300");

/// The row of one `HHDFS00000300` answer for `ticker` on `venue`; `None` unless the answer echoes
/// the request (`rsym` = `D` + venue + KIS ticker — a wrong venue answers `rt_cd = 0` with blank
/// fields, `live::sweep::us_price_quote`'s rule) or carries no `output`. `index_value` = `last`,
/// `day_change_pct` = `rate` (from the previous close), verbatim; an ETF has no member breadth.
///
/// # Errors
///
/// A row that breaks the contract.
pub fn parse_us_index_answer(
    body: &Value,
    ticker: &str,
    venue: &str,
    received_ns: i64,
) -> Result<Option<SectorIndexRow>, StreamError> {
    let output = match body.get("output") {
        Some(Value::Object(_)) => body.get("output"),
        Some(Value::Array(lines)) => lines.first(),
        _ => None,
    };
    let Some(output) = output.filter(|output| output.is_object()) else {
        return Ok(None);
    };
    let expected = format!(
        "D{venue}{}",
        stock_provider::kis::symbols::to_kis_us(ticker)
    );
    if text_of(output, "rsym").as_deref() != Some(expected.as_str()) {
        return Ok(None);
    }
    let row = SectorIndexRow {
        market: MarketId::Us.code().to_string(),
        ts_ns: received_ns,
        index_id: ticker.to_string(),
        kis_code: venue.to_string(),
        board: "US".to_string(),
        index_value: text_of(output, "last"),
        day_change_pct: text_of(output, "rate"),
        advancers: None,
        decliners: None,
        unchanged: None,
        limit_up: None,
        limit_down: None,
        pit_available_at_ns: received_ns,
        ingested_at_ns: received_ns,
        source_id: SECTOR_INDEX_SOURCE_ID.to_string(),
        revision: 0,
    };
    row.check()?;
    Ok(Some(row))
}
/// The KIS industry codes of the atlas KR sectors (module doc): KOSPI 24, KOSDAQ 22 —
/// `kr_sector_indexes.v1.json` and `regime_basis.v1.json` `markets.KR.sector_indexes`, the same
/// list (`stock-host` `tests/sector_index.rs` holds the three in step).
pub const KR_SECTOR_INDEX_CODES: [&str; 46] = [
    "0005", "0006", "0007", "0008", "0009", "0010", "0011", "0012", "0013", "0014", "0015", "0016",
    "0017", "0018", "0019", "0020", "0021", "0024", "0025", "0026", "0027", "0028", "0029", "0030",
    "1006", "1009", "1010", "1011", "1013", "1014", "1015", "1019", "1020", "1021", "1022", "1023",
    "1024", "1025", "1026", "1027", "1028", "1029", "1030", "1031", "1032", "1033",
];
/// The single bucket of the day's partition.
const BUCKETS: u16 = 1;
/// The key the day's partition is placed by (one partition a day).
const PARTITION_KEY: &str = "SECTOR_INDEXES";

/// The lake id of KIS industry code `code`.
pub fn index_id(code: &str) -> String {
    format!("{SECTOR_INDEX_PREFIX}{code}")
}

/// The board of a KIS industry code: `0xxx` KOSPI, `1xxx` KOSDAQ; `None` otherwise.
pub fn board_of(code: &str) -> Option<&'static str> {
    if code.len() != 4 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    match code.as_bytes()[0] {
        b'0' => Some("KOSPI"),
        b'1' => Some("KOSDAQ"),
        _ => None,
    }
}

/// One answered industry index of one poll (module doc, "What a row says").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SectorIndexRow {
    /// Market code (`KR`).
    pub market: String,
    /// The answer's receipt.
    pub ts_ns: i64,
    /// `KRIDX<kis_code>`.
    pub index_id: String,
    /// The KIS industry code asked.
    pub kis_code: String,
    /// `KOSPI` or `KOSDAQ`.
    pub board: String,
    /// `bstp_nmix_prpr`, verbatim.
    pub index_value: Option<String>,
    /// `bstp_nmix_prdy_ctrt` (signed percent from the previous close), verbatim.
    pub day_change_pct: Option<String>,
    /// `ascn_issu_cnt`: members up today, verbatim.
    pub advancers: Option<String>,
    /// `down_issu_cnt`: members down today, verbatim.
    pub decliners: Option<String>,
    /// `stnr_issu_cnt`: members unchanged, verbatim.
    pub unchanged: Option<String>,
    /// `uplm_issu_cnt`: members at the upper limit, verbatim.
    pub limit_up: Option<String>,
    /// `lslm_issu_cnt`: members at the lower limit, verbatim.
    pub limit_down: Option<String>,
    /// When the value became knowable: the receipt.
    pub pit_available_at_ns: i64,
    /// When this process received the answer.
    pub ingested_at_ns: i64,
    /// Always [`SECTOR_INDEX_SOURCE_ID`] here.
    pub source_id: String,
    /// `0` on first commit, `+1` per correction appended over a published row.
    pub revision: u32,
}

impl SectorIndexRow {
    /// The commit key: `(index_id, ts_ns, revision)`.
    pub fn key(&self) -> (String, i64, u32) {
        (self.index_id.clone(), self.ts_ns, self.revision)
    }

    /// The `sector_index_snap.v1` row contract: KR, an id that is `KRIDX` + its four-digit code,
    /// the code's board, a named source, the PIT order `ts <= available <= ingested`, every value
    /// absent or a non-blank trimmed string.
    ///
    /// # Errors
    ///
    /// [`StreamError::SectorIndexRow`] naming the broken rule.
    pub fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: String| -> Result<(), StreamError> {
            Err(StreamError::SectorIndexRow {
                reason: format!(
                    "{} at {} revision {}: {reason}",
                    self.index_id, self.ts_ns, self.revision
                ),
            })
        };
        match MarketId::from_code(&self.market).ok() {
            Some(MarketId::Kr) => {}
            // A US index ETF (module doc, "US"): its ticker, the KIS venue it was asked on.
            Some(MarketId::Us) => {
                if self.index_id.is_empty()
                    || !self
                        .index_id
                        .bytes()
                        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
                {
                    return refuse(format!("{:?} is not a US ticker", self.index_id));
                }
                if !US_VENUES.contains(&self.kis_code.as_str()) || self.board != "US" {
                    return refuse(format!(
                        "a US row names its KIS venue ({}) and board US, not {} / {}",
                        US_VENUES.join("/"),
                        self.kis_code,
                        self.board
                    ));
                }
                return self.check_common(refuse);
            }
            None => return refuse(format!("{:?} is not a market", self.market)),
        }
        let Some(board) = board_of(&self.kis_code) else {
            return refuse(format!("{:?} is not a KIS industry code", self.kis_code));
        };
        if self.index_id != index_id(&self.kis_code) {
            return refuse(format!(
                "the id of {} is {}",
                self.kis_code,
                index_id(&self.kis_code)
            ));
        }
        if self.board != board {
            return refuse(format!(
                "{} is a {board} code, not {}",
                self.kis_code, self.board
            ));
        }
        self.check_common(refuse)
    }

    /// The rules of every market's row: a named source, the PIT order, trimmed non-blank values.
    fn check_common(
        &self,
        refuse: impl Fn(String) -> Result<(), StreamError>,
    ) -> Result<(), StreamError> {
        if self.source_id.trim().is_empty() {
            return refuse("the source must be named".to_string());
        }
        if self.ts_ns > self.pit_available_at_ns || self.pit_available_at_ns > self.ingested_at_ns {
            return refuse(format!(
                "clocks {} / {} / {} break ts <= available <= ingested",
                self.ts_ns, self.pit_available_at_ns, self.ingested_at_ns
            ));
        }
        for value in [
            &self.index_value,
            &self.day_change_pct,
            &self.advancers,
            &self.decliners,
            &self.unchanged,
            &self.limit_up,
            &self.limit_down,
        ]
        .into_iter()
        .flatten()
        {
            if value.trim() != value || value.is_empty() {
                return refuse(format!("value {value:?} is not trimmed and non-blank"));
            }
        }
        Ok(())
    }

    /// Whether two rows state the same answer: everything but the delivery clocks. Destructured
    /// so a column added later fails to compile here.
    pub fn same_observation(&self, other: &SectorIndexRow) -> bool {
        let Self {
            market,
            ts_ns,
            index_id,
            kis_code,
            board,
            index_value,
            day_change_pct,
            advancers,
            decliners,
            unchanged,
            limit_up,
            limit_down,
            pit_available_at_ns: _,
            ingested_at_ns: _,
            source_id,
            revision,
        } = self;
        market == &other.market
            && ts_ns == &other.ts_ns
            && index_id == &other.index_id
            && kis_code == &other.kis_code
            && board == &other.board
            && index_value == &other.index_value
            && day_change_pct == &other.day_change_pct
            && advancers == &other.advancers
            && decliners == &other.decliners
            && unchanged == &other.unchanged
            && limit_up == &other.limit_up
            && limit_down == &other.limit_down
            && source_id == &other.source_id
            && revision == &other.revision
    }
}

/// The trimmed non-blank text of `key` in `line` (a string or a number answered as one).
fn text_of(line: &Value, key: &str) -> Option<String> {
    let text = match line.get(key)? {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// The row of one `FHPUP02100000` answer for `code` (module doc, "What a row says"); `None` when
/// the answer carries no `output` object (the call's health counts it).
///
/// # Errors
///
/// A code that is no KIS industry code, or a row that breaks the contract.
pub fn parse_index_answer(
    body: &Value,
    code: &str,
    received_ns: i64,
) -> Result<Option<SectorIndexRow>, StreamError> {
    let Some(board) = board_of(code) else {
        return Err(StreamError::SectorIndexRow {
            reason: format!("{code:?} is not a KIS industry code"),
        });
    };
    let output = match body.get("output") {
        Some(Value::Object(_)) => body.get("output"),
        Some(Value::Array(lines)) => lines.first(),
        _ => None,
    };
    let Some(output) = output.filter(|output| output.is_object()) else {
        return Ok(None);
    };
    let row = SectorIndexRow {
        market: MarketId::Kr.code().to_string(),
        ts_ns: received_ns,
        index_id: index_id(code),
        kis_code: code.to_string(),
        board: board.to_string(),
        index_value: text_of(output, "bstp_nmix_prpr"),
        day_change_pct: text_of(output, "bstp_nmix_prdy_ctrt"),
        advancers: text_of(output, "ascn_issu_cnt"),
        decliners: text_of(output, "down_issu_cnt"),
        unchanged: text_of(output, "stnr_issu_cnt"),
        limit_up: text_of(output, "uplm_issu_cnt"),
        limit_down: text_of(output, "lslm_issu_cnt"),
        pit_available_at_ns: received_ns,
        ingested_at_ns: received_ns,
        source_id: SECTOR_INDEX_SOURCE_ID.to_string(),
        revision: 0,
    };
    row.check()?;
    Ok(Some(row))
}

/// The day's partition below the `sector_index_snap` dataset (module doc, "Layout").
///
/// # Errors
///
/// As [`quotes_partition`].
pub fn sector_index_partition(market: MarketId, date_iso: &str) -> Result<String, StreamError> {
    quotes_partition(market, date_iso, PARTITION_KEY, BUCKETS)
}

/// One partition's worth of rows, ready for [`SectorIndexWriter::commit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectorIndexCommitUnit {
    /// Partition relative to the dataset ([`sector_index_partition`]).
    pub partition: String,
    /// New rows, sorted by the commit key.
    pub rows: Vec<SectorIndexRow>,
    /// Upstream provenance: the TR and the session date.
    pub source_revisions: Vec<String>,
}

/// The sweep's rows as the day's unit (one partition a day).
///
/// # Errors
///
/// A partition that cannot be placed.
pub fn sector_index_commit_units(
    mut rows: Vec<SectorIndexRow>,
    session: &SessionSpec,
) -> Result<Vec<SectorIndexCommitUnit>, StreamError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let date = session.date_iso();
    let mut source_revisions = vec![
        format!(
            "{SECTOR_INDEX_SOURCE_ID}:{}:{date}",
            match session.market() {
                MarketId::Kr => SECTOR_INDEX_ENDPOINT.1,
                MarketId::Us => US_INDEX_ENDPOINT.1,
            }
        ),
        stock_symbol::id_scheme_marker(stock_feed::IdScheme::Raw.code()),
    ];
    source_revisions.sort();
    rows.sort_by_key(SectorIndexRow::key);
    Ok(vec![SectorIndexCommitUnit {
        partition: sector_index_partition(session.market(), date)?,
        rows,
        source_revisions,
    }])
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a SectorIndexRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut market = Vec::with_capacity(count);
    let mut ts = Vec::with_capacity(count);
    let mut id = Vec::with_capacity(count);
    let mut code = Vec::with_capacity(count);
    let mut board = Vec::with_capacity(count);
    let mut value = Vec::with_capacity(count);
    let mut change = Vec::with_capacity(count);
    let mut up = Vec::with_capacity(count);
    let mut down = Vec::with_capacity(count);
    let mut flat = Vec::with_capacity(count);
    let mut upper = Vec::with_capacity(count);
    let mut lower = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        market.push(row.market.clone());
        ts.push(row.ts_ns);
        id.push(row.index_id.clone());
        code.push(row.kis_code.clone());
        board.push(row.board.clone());
        value.push(row.index_value.clone());
        change.push(row.day_change_pct.clone());
        up.push(row.advancers.clone());
        down.push(row.decliners.clone());
        flat.push(row.unchanged.clone());
        upper.push(row.limit_up.clone());
        lower.push(row.limit_down.clone());
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source.push(row.source_id.clone());
        revision.push(row.revision);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(market)),
        Arc::new(Int64Array::from(ts)),
        Arc::new(StringArray::from(id)),
        Arc::new(StringArray::from(code)),
        Arc::new(StringArray::from(board)),
        Arc::new(StringArray::from(value)),
        Arc::new(StringArray::from(change)),
        Arc::new(StringArray::from(up)),
        Arc::new(StringArray::from(down)),
        Arc::new(StringArray::from(flat)),
        Arc::new(StringArray::from(upper)),
        Arc::new(StringArray::from(lower)),
        Arc::new(Int64Array::from(available)),
        Arc::new(Int64Array::from(ingested)),
        Arc::new(StringArray::from(source)),
        Arc::new(UInt32Array::from(revision)),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(sector_index_snap_schema_v1()),
        columns,
    )?)
}

/// The rows of a committed batch, each checked against the row contract.
///
/// # Errors
///
/// A missing column or a row that breaks the contract.
pub fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<SectorIndexRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
        kind: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::SectorIndexRow {
                reason: format!("committed batch has no {kind} column {name:?}"),
            })
    }
    let text = |array: &StringArray, index: usize| {
        (!array.is_null(index)).then(|| array.value(index).to_string())
    };
    let market = column::<StringArray>(batch, "market", "Utf8")?;
    let ts = column::<Int64Array>(batch, "ts_ns", "Int64")?;
    let id = column::<StringArray>(batch, "index_id", "Utf8")?;
    let code = column::<StringArray>(batch, "kis_code", "Utf8")?;
    let board = column::<StringArray>(batch, "board", "Utf8")?;
    let value = column::<StringArray>(batch, "index_value", "Utf8")?;
    let change = column::<StringArray>(batch, "day_change_pct", "Utf8")?;
    let up = column::<StringArray>(batch, "advancers", "Utf8")?;
    let down = column::<StringArray>(batch, "decliners", "Utf8")?;
    let flat = column::<StringArray>(batch, "unchanged", "Utf8")?;
    let upper = column::<StringArray>(batch, "limit_up", "Utf8")?;
    let lower = column::<StringArray>(batch, "limit_down", "Utf8")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns", "Int64")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns", "Int64")?;
    let source = column::<StringArray>(batch, "source_id", "Utf8")?;
    let revision = column::<UInt32Array>(batch, "revision", "UInt32")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let row = SectorIndexRow {
            market: market.value(index).to_string(),
            ts_ns: ts.value(index),
            index_id: id.value(index).to_string(),
            kis_code: code.value(index).to_string(),
            board: board.value(index).to_string(),
            index_value: text(value, index),
            day_change_pct: text(change, index),
            advancers: text(up, index),
            decliners: text(down, index),
            unchanged: text(flat, index),
            limit_up: text(upper, index),
            limit_down: text(lower, index),
            pit_available_at_ns: available.value(index),
            ingested_at_ns: ingested.value(index),
            source_id: source.value(index).to_string(),
            revision: revision.value(index),
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// One committed generation of a `sector_index_snap` partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedSectorIndexes {
    /// Generation that was read.
    pub generation: u64,
    /// Upstream provenance recorded in the manifest.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified, in manifest order.
    pub rows: Vec<SectorIndexRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of a `sector_index_snap` partition. `Ok(None)` = nothing
/// committed.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract.
pub fn read_committed_sector_indexes(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedSectorIndexes>, StreamError> {
    let partition_dir = layout::partition_dir(root, SECTOR_INDEX_SNAP_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, SECTOR_INDEX_SNAP_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(
        root,
        SECTOR_INDEX_SNAP_DATASET,
        partition,
        outcome.generation,
    )?;
    if manifest.schema_version() != SECTOR_INDEX_SNAP_V1 {
        return Err(StreamError::SectorIndexRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads \
                 {SECTOR_INDEX_SNAP_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedSectorIndexes {
        generation: outcome.generation,
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

type SectorIndexKey = (String, i64, u32);

#[derive(Debug, Default)]
struct SectorIndexPartition {
    generation: u64,
    rows: BTreeMap<SectorIndexKey, SectorIndexRow>,
    source_revisions: BTreeSet<String>,
}

/// Commits [`SectorIndexCommitUnit`]s, holding the day's partition (the ranking writer's rules: a
/// snapshot generation seeded from the committed one; a published row never overwritten — the
/// same row again is a no-op, a different one under its key is appended as the next revision).
#[derive(Debug)]
pub struct SectorIndexWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, SectorIndexPartition>,
    promotions: u64,
}

impl SectorIndexWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> SectorIndexWriter {
        SectorIndexWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            partitions: BTreeMap::new(),
            promotions: 0,
        }
    }

    /// Rows appended as a new revision instead of overwriting a published one.
    pub const fn promotions(&self) -> u64 {
        self.promotions
    }

    /// Merges a unit into its partition and commits the whole partition.
    ///
    /// # Errors
    ///
    /// A row that breaks the contract, a partially readable committed generation, a lake failure.
    pub fn commit(
        &mut self,
        unit: &SectorIndexCommitUnit,
    ) -> Result<GenerationManifest, StreamError> {
        self.load(&unit.partition)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::SectorIndexRow {
                reason: format!("partition {} vanished after load", unit.partition),
            });
        };
        for row in &unit.rows {
            row.check()?;
            match state.rows.get(&row.key()) {
                None => {
                    state.rows.insert(row.key(), row.clone());
                }
                Some(existing) if existing.same_observation(row) => {}
                Some(_) => {
                    let next = state
                        .rows
                        .range(
                            (row.index_id.clone(), row.ts_ns, 0)
                                ..=(row.index_id.clone(), row.ts_ns, u32::MAX),
                        )
                        .map(|((_, _, revision), _)| *revision)
                        .next_back()
                        .map_or(row.revision, |top| top.saturating_add(1));
                    let promoted = SectorIndexRow {
                        revision: next,
                        ..row.clone()
                    };
                    self.promotions = self.promotions.saturating_add(1);
                    state.rows.insert(promoted.key(), promoted);
                }
            }
        }
        for revision in &unit.source_revisions {
            state.source_revisions.insert(revision.clone());
        }
        let batches = [rows_to_batch(state.rows.values())?];
        let revisions: Vec<String> = state.source_revisions.iter().cloned().collect();
        let manifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: SECTOR_INDEX_SNAP_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: SECTOR_INDEX_SNAP_V1,
            key_columns: &SECTOR_INDEX_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        Ok(manifest)
    }

    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = SectorIndexPartition::default();
        if let Some(committed) = read_committed_sector_indexes(&self.root, partition)? {
            if !committed.quarantined.is_empty() {
                return Err(StreamError::SectorIndexRow {
                    reason: format!(
                        "partition {partition} generation {} has {} unreadable file(s); recover \
                         it before polling into it",
                        committed.generation,
                        committed.quarantined.len()
                    ),
                });
            }
            state.generation = committed.generation;
            state
                .source_revisions
                .extend(committed.source_revisions.iter().cloned());
            for row in committed.rows {
                state.rows.insert(row.key(), row);
            }
        }
        self.partitions.insert(partition.to_string(), state);
        Ok(())
    }
}

// ── the poll ─────────────────────────────────────────────────────────────────

/// The industry index poll's health, as the collector publishes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SectorIndexView {
    /// Sweeps run.
    pub sweeps: u64,
    /// Calls answered, this session.
    pub calls: u64,
    /// Calls that failed (no row written), this session.
    pub failed: u64,
    /// Answers without an `output` object, this session.
    pub empty: u64,
    /// Answered rows without an index value, this session.
    pub valueless: u64,
    /// Rows the last sweep wrote.
    pub last_rows: u64,
    /// Duration of the last sweep, ms.
    pub last_sweep_ms: u64,
    /// Up to five codes whose last call failed, with the error.
    pub errors: Vec<String>,
}

/// One session's index poll (module doc): KR the industry indexes, US the index ETFs.
#[derive(Debug)]
pub struct SectorIndexPoll {
    session: SessionSpec,
    codes: Vec<String>,
    view: SectorIndexView,
    /// Per code, the last call's error.
    last: BTreeMap<String, Option<String>>,
}

impl SectorIndexPoll {
    /// A poll of `session` asking, KR, every code of [`KR_SECTOR_INDEX_CODES`] and
    /// [`COMPOSITE_CODES`]; US, every ETF of [`US_SECTOR_INDEXES`] (`<venue>:<ticker>`).
    pub fn new(session: SessionSpec) -> SectorIndexPoll {
        let codes = match session.market() {
            MarketId::Kr => COMPOSITE_CODES
                .iter()
                .chain(KR_SECTOR_INDEX_CODES.iter())
                .map(|code| (*code).to_string())
                .collect(),
            MarketId::Us => US_SECTOR_INDEXES
                .iter()
                .map(|(ticker, venue)| format!("{venue}:{ticker}"))
                .collect(),
        };
        SectorIndexPoll::with_codes(session, codes)
    }

    /// A poll of `session` asking `codes` (KR industry codes; US `<venue>:<ticker>`).
    pub fn with_codes(session: SessionSpec, codes: Vec<String>) -> SectorIndexPoll {
        SectorIndexPoll {
            session,
            codes,
            view: SectorIndexView::default(),
            last: BTreeMap::new(),
        }
    }

    /// The session.
    pub const fn session(&self) -> &SessionSpec {
        &self.session
    }

    /// Health so far.
    pub fn view(&self) -> &SectorIndexView {
        &self.view
    }

    /// One sweep: every code, once. A failed call is counted, no row, and the sweep goes on.
    ///
    /// # Errors
    ///
    /// A clock that cannot be read or a row that breaks the contract.
    pub async fn sweep<A: QuoteApi>(
        &mut self,
        api: &mut A,
    ) -> Result<Vec<SectorIndexCommitUnit>, StreamError> {
        let started = api.now_ns()?;
        let mut rows = Vec::new();
        let market = self.session.market();
        for code in self.codes.clone() {
            let answered = match market {
                MarketId::Kr => {
                    let (path, tr) = SECTOR_INDEX_ENDPOINT;
                    let params = [
                        ("FID_COND_MRKT_DIV_CODE", "U"),
                        ("FID_INPUT_ISCD", code.as_str()),
                    ];
                    api.get(path, tr, &params).await
                }
                MarketId::Us => {
                    let (venue, ticker) = code.split_once(':').unwrap_or(("", code.as_str()));
                    let symbol = stock_provider::kis::symbols::to_kis_us(ticker);
                    let (path, tr) = US_INDEX_ENDPOINT;
                    let params = [("AUTH", ""), ("EXCD", venue), ("SYMB", symbol.as_ref())];
                    api.get(path, tr, &params).await
                }
            };
            match answered {
                Ok(body) => {
                    let received = api.now_ns()?;
                    self.view.calls += 1;
                    let parsed = match market {
                        MarketId::Kr => parse_index_answer(&body, &code, received)?,
                        MarketId::Us => {
                            let (venue, ticker) =
                                code.split_once(':').unwrap_or(("", code.as_str()));
                            parse_us_index_answer(&body, ticker, venue, received)?
                        }
                    };
                    match parsed {
                        Some(row) => {
                            if row.index_value.is_none() {
                                self.view.valueless += 1;
                            }
                            rows.push(row);
                        }
                        None => self.view.empty += 1,
                    }
                    self.last.insert(code, None);
                }
                Err(error) => {
                    self.view.failed += 1;
                    self.last.insert(code, Some(error.to_string()));
                }
            }
        }
        let ended = api.now_ns()?;
        self.view.sweeps += 1;
        self.view.last_rows = rows.len() as u64;
        self.view.last_sweep_ms =
            u64::try_from(ended.saturating_sub(started) / 1_000_000).unwrap_or(u64::MAX);
        self.view.errors = self
            .last
            .iter()
            .filter_map(|(code, last)| last.as_ref().map(|error| format!("{code}: {error}")))
            .take(5)
            .collect();
        sector_index_commit_units(rows, &self.session)
    }
}

/// Runs the industry index poll of `poll`'s session until `shutdown` turns true or the regular
/// session is over: a sweep every [`SECTOR_INDEX_POLL_PERIOD`] from the open, its rows and its
/// health sent on `events`.
///
/// # Errors
///
/// A clock that cannot be read, a row that breaks the contract, or the collector gone; a failed
/// call is never fatal.
pub async fn run<A: QuoteApi + Send>(
    mut api: A,
    mut poll: SectorIndexPoll,
    events: mpsc::Sender<TapeEvent>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let (open_ns, close_ns) = regular_hours(poll.session());
    loop {
        let now = api.now_ns()?;
        if now >= close_ns {
            return Ok(());
        }
        let started = tokio::time::Instant::now();
        if now >= open_ns {
            let units = {
                let sweep = poll.sweep(&mut api);
                tokio::pin!(sweep);
                tokio::select! {
                    units = &mut sweep => units?,
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return Ok(());
                        }
                        sweep.await?
                    }
                }
            };
            if !units.is_empty() {
                events
                    .send(TapeEvent::SectorIndexes(units))
                    .await
                    .map_err(|_| StreamError::EventChannelClosed)?;
            }
            events
                .send(TapeEvent::SectorIndexesView(poll.view().clone()))
                .await
                .map_err(|_| StreamError::EventChannelClosed)?;
        }
        let wait = if now < open_ns {
            Duration::from_nanos(u64::try_from(open_ns - now).unwrap_or(0))
        } else {
            SECTOR_INDEX_POLL_PERIOD.saturating_sub(started.elapsed())
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_is_one_row_with_its_values_verbatim() {
        let body = json!({"rt_cd": "0", "output": {
            "bstp_nmix_prpr": "3125.40", "bstp_nmix_prdy_ctrt": " -1.25 ", "ascn_issu_cnt": "10"
        }});
        let row = parse_index_answer(&body, "1028", 5)
            .expect("parsed")
            .expect("a row");
        assert_eq!(row.index_id, "KRIDX1028");
        assert_eq!(row.board, "KOSDAQ");
        assert_eq!(row.index_value.as_deref(), Some("3125.40"));
        assert_eq!(row.day_change_pct.as_deref(), Some("-1.25"));
        assert_eq!(row.advancers.as_deref(), Some("10"));
        assert_eq!(
            row.decliners, None,
            "a field the answer lacks is None, never 0"
        );
        assert_eq!((row.ts_ns, row.pit_available_at_ns), (5, 5));
        // An answer without the values is a row that says so; one without output is no row.
        let blank = parse_index_answer(&json!({"output": {"bstp_nmix_prpr": ""}}), "0013", 5)
            .expect("parsed")
            .expect("a row");
        assert_eq!((blank.index_value, blank.day_change_pct), (None, None));
        assert_eq!(
            parse_index_answer(&json!({"rt_cd": "1"}), "0013", 5).expect("ok"),
            None
        );
        assert!(parse_index_answer(&body, "13", 5).is_err());
    }

    #[test]
    fn the_row_contract_refuses_what_a_reader_would_misread() {
        let body = json!({"output": {"bstp_nmix_prpr": "1", "bstp_nmix_prdy_ctrt": "0.5"}});
        let good = parse_index_answer(&body, "0013", 5)
            .expect("ok")
            .expect("row");
        assert!(good.check().is_ok());
        let wrong_board = SectorIndexRow {
            board: "KOSDAQ".to_string(),
            ..good.clone()
        };
        assert!(wrong_board.check().is_err());
        let wrong_id = SectorIndexRow {
            index_id: "KRIDX0014".to_string(),
            ..good.clone()
        };
        assert!(wrong_id.check().is_err());
        let late = SectorIndexRow {
            ingested_at_ns: 4,
            ..good
        };
        assert!(late.check().is_err());
    }

    #[test]
    fn a_us_answer_is_the_etf_row_only_when_it_echoes_the_request() {
        let body = json!({"rt_cd": "0", "output": {
            "rsym": "DAMSXLK", "last": "231.40", "rate": "+0.85", "base": "229.45"
        }});
        let row = parse_us_index_answer(&body, "XLK", "AMS", 7)
            .expect("parsed")
            .expect("a row");
        assert_eq!(
            (
                row.market.as_str(),
                row.index_id.as_str(),
                row.kis_code.as_str()
            ),
            ("US", "XLK", "AMS")
        );
        assert_eq!(row.index_value.as_deref(), Some("231.40"));
        assert_eq!(row.day_change_pct.as_deref(), Some("+0.85"));
        assert_eq!(row.advancers, None, "an ETF has no member breadth");
        // A wrong venue answers blank: no row.
        assert_eq!(
            parse_us_index_answer(&body, "XLK", "NAS", 7).expect("ok"),
            None
        );
        let us_poll_codes: Vec<String> = US_SECTOR_INDEXES
            .iter()
            .map(|(ticker, venue)| format!("{venue}:{ticker}"))
            .collect();
        assert_eq!(us_poll_codes.len(), 13);
        assert!(us_poll_codes.contains(&"NAS:QQQ".to_string()));
    }

    #[test]
    fn the_codes_are_the_atlas_sectors_of_both_boards() {
        assert_eq!(
            KR_SECTOR_INDEX_CODES
                .iter()
                .filter(|code| board_of(code) == Some("KOSPI"))
                .count(),
            24
        );
        let unique: BTreeSet<&str> = KR_SECTOR_INDEX_CODES.iter().copied().collect();
        assert_eq!(unique.len(), 46);
        assert!(COMPOSITE_CODES.iter().all(|code| !unique.contains(code)));
    }
}
