//! The KRX opening call's expected price of the runner's KR lots and working orders, polled over
//! REST before the open — the `open_auction` dataset (`open_auction.v1`, FIX-1025 D4).
//!
//! ```text
//!  hot_demand.v1 (runtime) ─▶ collector: tape targets ── TapeTarget::held_due (lots · working
//!                                                          orders: a qty-0 resting entry is one)
//!                                 │
//!                                 ▼
//!  tape cycle, KR, [open − 5 min 30 s, open − 30 s) ── FHKST01010200 `J` ─▶ OpenAuctionRow
//!     │  (the tape's own client and pacer: no new budget)          │ TapeBatch::open_auction
//!     ▼                                                            ▼
//!  lake/canonical/open_auction/market=KR/tf=S1/date=…/bucket=NN ◀── OpenAuctionWriter (tape lane)
//!                                                                    │
//!  runner: stock_host composition `extended_tape.rs` ── `Sources::set_open_estimate` (D5)
//! ```
//!
//! # Why this answer
//!
//! A resting `DAY` limit at `E` placed before 09:00 joins the KRX opening call and fills at the
//! call's single price. A gap open below the scenario's invalidation line `X` fills it into a
//! broken setup before any regular print exists (FIX-1025 §1-7: the only price cancel of a resting
//! entry runs on a print). The call's running expected price is the one pre-open price KRX
//! publishes for its own book: `FHKST01010200` (주식현재가 호가/예상체결, division `J`) answers it
//! as `output2.antc_cnpr` (예상 체결가), beside `antc_vol` (예상 거래량), `antc_cntg_vrss` /
//! `antc_cntg_vrss_sign` (예상 체결 대비 · 부호), `antc_mkop_cls_code` (예상 장운영 구분) and
//! `stck_sdpr` (기준가); `output1` is the book, `aspr_acpt_hour` its last change — the field list
//! of KIS's own example (`examples_llm/domestic_stock/inquire_asking_price_exp_ccn`). NXT's
//! pre-market prints (`crate::nxt`) are another venue's thin trading, not the KRX call. `output2`
//! is an object (an array of one is read as its element).
//!
//! # What a row says
//!
//! [`estimate_of`] reads `antc_cnpr`: a positive whole-won integer is the
//! [`OpenAuctionState::Estimate`]; `0` is [`OpenAuctionState::Zero`] (no price formed — never a
//! price of zero), an answer without it [`OpenAuctionState::Absent`], anything else
//! [`OpenAuctionState::NotNumeric`]. The answer's own strings are kept verbatim (trimmed) beside
//! the reading: what the call holds at 08:55 on the production quote host — populated, `0`, or a
//! value the call's random end still moves — is **not verified** in this repository and is read
//! from these rows on the first live mornings. A call that fails writes **no row**: the reader
//! takes "no row" as no estimate, never as a price.
//!
//! # When, which instruments, on what budget
//!
//! [`open_auction_window`]: from 5 min 30 s to 30 s before the session's regular open (KST
//! 08:54:30–08:59:30 on a standard day; a late open moves it with the open), KR trading days only.
//! The tape cycles once a minute ([`crate::tape::POLL_OFFSET`] after each minute boundary), so a
//! standard morning reads each target at 08:55:02, 08:56:02, 08:57:02, 08:58:02 and 08:59:02 — five
//! readings, the first within seconds of the 08:55 check (FIX-1025 §2 D9).
//!
//! The targets are the tape's `held_due` ones — an open position or a working order claims them
//! (`OPEN_POSITION` · `PENDING_ORDER`; a resting entry's qty-0 lot is a `PENDING_ORDER`) — then
//! its `pre_open_due` ones (OVERHAUL-1103 D10): the candidates the runner seated for the morning
//! batch, whose not-yet-placed or placed entry the gap check re-plans on this price. The
//! tape's target does not tell a resting entry from a held position, so a held name is read too
//! (its row is evidence only; the runner's rule reads the entry rungs). One call per target per
//! cycle through the tape's own client — the tape's pacer (8 calls/s in the deployment) bounds it
//! with the minutes — until the cycle's deadline; tens of names take seconds. In the KR pre-open
//! the tape polls no KRX minute (division `J` has none), so these calls take nothing from it.
//!
//! # Layout
//!
//! The quotes' segments ([`crate::quotes::quotes_partition`]):
//! `open_auction/market=KR/tf=S1/date=<D>/bucket=<NN>`. A generation is a snapshot
//! ([`OpenAuctionWriter`] holds the day's rows of a partition and rewrites them all), so a restart
//! continues the morning.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::open_auction_schema_v1;
pub use stock_lake::schema::{OPEN_AUCTION_DATASET, OPEN_AUCTION_V1};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::quotes::quotes_partition;
use crate::tape::{
    KR_BOOK_PATH, KR_BOOK_TR, QuoteApi, TAPE_SOURCE_ID, TapeTarget, decimal_at, hhmmss_ns,
    regular_hours,
};

/// Commit key: one row per instrument per answer, `+1` per appended correction.
pub const OPEN_AUCTION_COMMIT_KEY: [&str; 3] = ["instrument_id", "ts_ns", "revision"];
/// `source_id` of every row: the collector's REST client.
pub const OPEN_AUCTION_SOURCE_ID: &str = TAPE_SOURCE_ID;

const SECOND_NS: i64 = 1_000_000_000;

/// The window opens this long before the regular open (KST 08:54:30 on a standard day).
pub const OPEN_AUCTION_FROM_NS: i64 = 330 * SECOND_NS;
/// The window closes this long before the regular open (KST 08:59:30): the call's last half
/// minute is left to the cancel a reading may bring.
pub const OPEN_AUCTION_UNTIL_NS: i64 = 30 * SECOND_NS;

/// What one answer says of the call's expected price (module doc, "What a row says").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OpenAuctionState {
    /// `antc_cnpr` is a positive whole-won price.
    Estimate,
    /// `antc_cnpr` is `0`: no price formed.
    Zero,
    /// No `output2`, or no `antc_cnpr` in it.
    Absent,
    /// `antc_cnpr` is neither a positive integer nor `0`.
    NotNumeric,
}

impl OpenAuctionState {
    /// The stored spelling.
    pub const fn code(self) -> &'static str {
        match self {
            OpenAuctionState::Estimate => "ESTIMATE",
            OpenAuctionState::Zero => "ZERO",
            OpenAuctionState::Absent => "ABSENT",
            OpenAuctionState::NotNumeric => "NOT_NUMERIC",
        }
    }

    /// Parses [`OpenAuctionState::code`].
    ///
    /// # Errors
    ///
    /// [`StreamError::OpenAuctionRow`] for another spelling.
    pub fn from_code(code: &str) -> Result<OpenAuctionState, StreamError> {
        match code {
            "ESTIMATE" => Ok(OpenAuctionState::Estimate),
            "ZERO" => Ok(OpenAuctionState::Zero),
            "ABSENT" => Ok(OpenAuctionState::Absent),
            "NOT_NUMERIC" => Ok(OpenAuctionState::NotNumeric),
            other => Err(StreamError::OpenAuctionRow {
                reason: format!("{other:?} is not an open auction state"),
            }),
        }
    }
}

/// The reading of `antc_cnpr` as the answer gave it (module doc): the state, and the price in
/// whole won only for [`OpenAuctionState::Estimate`].
pub fn estimate_of(antc_cnpr: Option<&str>) -> (OpenAuctionState, Option<i64>) {
    let Some(raw) = antc_cnpr else {
        return (OpenAuctionState::Absent, None);
    };
    match decimal_at(raw, 0) {
        Some(0) => (OpenAuctionState::Zero, None),
        Some(price) if price > 0 => (OpenAuctionState::Estimate, Some(price)),
        _ => (OpenAuctionState::NotNumeric, None),
    }
}

/// `antc_vol` as a non-negative whole number of shares; `None` otherwise.
pub fn volume_of(antc_vol: Option<&str>) -> Option<i64> {
    antc_vol
        .and_then(|raw| decimal_at(raw, 0))
        .filter(|volume| *volume >= 0)
}

/// The window of `session` (module doc, "When"): `[open − 5 min 30 s, open − 30 s)`, KR trading
/// days only.
pub fn open_auction_window(session: &SessionSpec) -> Option<(i64, i64)> {
    if session.market() != MarketId::Kr || !session.is_trading_day() {
        return None;
    }
    let (open_ns, _) = regular_hours(session);
    Some((
        open_ns - OPEN_AUCTION_FROM_NS,
        open_ns - OPEN_AUCTION_UNTIL_NS,
    ))
}

/// Whether a tape cycle at `now_ns` reads the expected prices ([`open_auction_window`]).
pub fn polls_at(session: &SessionSpec, now_ns: i64) -> bool {
    open_auction_window(session).is_some_and(|(from, until)| (from..until).contains(&now_ns))
}

/// One committed row, in the exact column order of `open_auction.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAuctionRow {
    /// The KRX short code.
    pub instrument_id: String,
    /// Market code (`KR`).
    pub market: String,
    /// The answer's receipt: the instant the expected price is as of.
    pub ts_ns: i64,
    /// What `antc_cnpr` says ([`estimate_of`]).
    pub state: OpenAuctionState,
    /// The expected price in whole won; `Some` only for [`OpenAuctionState::Estimate`].
    pub expected_price: Option<i64>,
    /// `antc_vol` as shares ([`volume_of`]).
    pub expected_volume: Option<i64>,
    /// The book's last change (`output1.aspr_acpt_hour` on the session date); `None` when the
    /// answer states none, or one after its receipt.
    pub book_at_ns: Option<i64>,
    /// `output2.antc_cnpr`, verbatim (trimmed); `None` when absent or blank.
    pub antc_cnpr: Option<String>,
    /// `output2.antc_vol`, as `antc_cnpr`.
    pub antc_vol: Option<String>,
    /// `output2.antc_cntg_vrss` (예상 체결 대비), as `antc_cnpr`.
    pub antc_cntg_vrss: Option<String>,
    /// `output2.antc_cntg_vrss_sign` (its sign code), as `antc_cnpr`.
    pub antc_cntg_vrss_sign: Option<String>,
    /// `output2.antc_mkop_cls_code` (예상 장운영 구분), as `antc_cnpr`.
    pub antc_mkop_cls_code: Option<String>,
    /// `output2.stck_sdpr` (기준가), as `antc_cnpr`.
    pub stck_sdpr: Option<String>,
    /// `output1.aspr_acpt_hour` (호가 접수 시간, KST `HHMMSS`), as `antc_cnpr`.
    pub aspr_acpt_hour: Option<String>,
    /// When the reading became knowable: the receipt.
    pub pit_available_at_ns: i64,
    /// When this process received the answer.
    pub ingested_at_ns: i64,
    /// Always [`OPEN_AUCTION_SOURCE_ID`] here.
    pub source_id: String,
    /// `0` on first commit, `+1` per correction appended over a published row.
    pub revision: u32,
}

impl OpenAuctionRow {
    /// The commit key: `(instrument_id, ts_ns, revision)`.
    pub fn key(&self) -> (String, i64, u32) {
        (self.instrument_id.clone(), self.ts_ns, self.revision)
    }

    /// The `open_auction.v1` row contract: a named KR instrument and source; the PIT order
    /// `ts <= available <= ingested` and a book change at or before the receipt; every verbatim
    /// field absent or a trimmed non-blank string; and the state, price and volume those strings
    /// say.
    ///
    /// # Errors
    ///
    /// [`StreamError::OpenAuctionRow`] naming the broken rule.
    pub fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: String| -> Result<(), StreamError> {
            Err(StreamError::OpenAuctionRow {
                reason: format!(
                    "{} at {} revision {}: {reason}",
                    self.instrument_id, self.ts_ns, self.revision
                ),
            })
        };
        if self.instrument_id.trim().is_empty() || self.source_id.trim().is_empty() {
            return refuse("instrument and source must be named".to_string());
        }
        if MarketId::from_code(&self.market).ok() != Some(MarketId::Kr) {
            return refuse(format!(
                "{:?}: the opening call polled is KRX's, the market is KR",
                self.market
            ));
        }
        if self.ts_ns > self.pit_available_at_ns || self.pit_available_at_ns > self.ingested_at_ns {
            return refuse(format!(
                "clocks {} / {} / {} break ts <= available <= ingested",
                self.ts_ns, self.pit_available_at_ns, self.ingested_at_ns
            ));
        }
        if self.book_at_ns.is_some_and(|at| at > self.ts_ns) {
            return refuse("the book's change is after the answer's receipt".to_string());
        }
        for field in [
            &self.antc_cnpr,
            &self.antc_vol,
            &self.antc_cntg_vrss,
            &self.antc_cntg_vrss_sign,
            &self.antc_mkop_cls_code,
            &self.stck_sdpr,
            &self.aspr_acpt_hour,
        ]
        .into_iter()
        .flatten()
        {
            if field.trim() != field || field.is_empty() {
                return refuse(format!("field {field:?} is not trimmed and non-blank"));
            }
        }
        let said = estimate_of(self.antc_cnpr.as_deref());
        if said != (self.state, self.expected_price) {
            return refuse(format!(
                "antc_cnpr {:?} says {} {:?}, the row says {} {:?}",
                self.antc_cnpr,
                said.0.code(),
                said.1,
                self.state.code(),
                self.expected_price
            ));
        }
        if volume_of(self.antc_vol.as_deref()) != self.expected_volume {
            return refuse(format!(
                "antc_vol {:?} does not say volume {:?}",
                self.antc_vol, self.expected_volume
            ));
        }
        Ok(())
    }

    /// Whether two rows state the same answer: everything but the delivery clocks (a restart
    /// re-committing a held row is not a contradiction). Destructured so that a column added
    /// later fails to compile here.
    pub fn same_observation(&self, other: &OpenAuctionRow) -> bool {
        let Self {
            instrument_id,
            market,
            ts_ns,
            state,
            expected_price,
            expected_volume,
            book_at_ns,
            antc_cnpr,
            antc_vol,
            antc_cntg_vrss,
            antc_cntg_vrss_sign,
            antc_mkop_cls_code,
            stck_sdpr,
            aspr_acpt_hour,
            pit_available_at_ns: _,
            ingested_at_ns: _,
            source_id,
            revision,
        } = self;
        instrument_id == &other.instrument_id
            && market == &other.market
            && ts_ns == &other.ts_ns
            && state == &other.state
            && expected_price == &other.expected_price
            && expected_volume == &other.expected_volume
            && book_at_ns == &other.book_at_ns
            && antc_cnpr == &other.antc_cnpr
            && antc_vol == &other.antc_vol
            && antc_cntg_vrss == &other.antc_cntg_vrss
            && antc_cntg_vrss_sign == &other.antc_cntg_vrss_sign
            && antc_mkop_cls_code == &other.antc_mkop_cls_code
            && stck_sdpr == &other.stck_sdpr
            && aspr_acpt_hour == &other.aspr_acpt_hour
            && source_id == &other.source_id
            && revision == &other.revision
    }
}

/// An answer's object under `key`: the object itself, or the first element of an array.
fn object<'a>(body: &'a Value, key: &str) -> Option<&'a Value> {
    let value = match body.get(key)? {
        Value::Array(rows) => rows.first()?,
        other => other,
    };
    value.is_object().then_some(value)
}

/// A field verbatim, trimmed: a string, or a number's spelling; `None` when absent or blank.
fn verbatim(object: Option<&Value>, key: &str) -> Option<String> {
    let text = match object?.get(key)? {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// The row of one `FHKST01010200` answer of `instrument` on `session`, received at
/// `received_ns` (module doc, "What a row says"). An answer without `output2` is an
/// [`OpenAuctionState::Absent`] row — written, so the reader sees the instrument answered and
/// stated no price.
///
/// # Errors
///
/// [`StreamError::OpenAuctionRow`] for a row that breaks the row contract.
pub fn parse_kr_open_auction(
    body: &Value,
    instrument: &str,
    session: &SessionSpec,
    received_ns: i64,
) -> Result<OpenAuctionRow, StreamError> {
    let call = object(body, "output2");
    let book = object(body, "output1");
    let antc_cnpr = verbatim(call, "antc_cnpr");
    let antc_vol = verbatim(call, "antc_vol");
    let aspr_acpt_hour = verbatim(book, "aspr_acpt_hour");
    let (state, expected_price) = estimate_of(antc_cnpr.as_deref());
    let book_at_ns = aspr_acpt_hour
        .as_deref()
        .and_then(hhmmss_ns)
        .map(|offset| session.midnight_ns() + offset)
        .filter(|at| *at <= received_ns);
    let row = OpenAuctionRow {
        instrument_id: instrument.to_string(),
        market: MarketId::Kr.code().to_string(),
        ts_ns: received_ns,
        state,
        expected_price,
        expected_volume: volume_of(antc_vol.as_deref()),
        book_at_ns,
        antc_cnpr,
        antc_vol,
        antc_cntg_vrss: verbatim(call, "antc_cntg_vrss"),
        antc_cntg_vrss_sign: verbatim(call, "antc_cntg_vrss_sign"),
        antc_mkop_cls_code: verbatim(call, "antc_mkop_cls_code"),
        stck_sdpr: verbatim(call, "stck_sdpr"),
        aspr_acpt_hour,
        pit_available_at_ns: received_ns,
        ingested_at_ns: received_ns,
        source_id: OPEN_AUCTION_SOURCE_ID.to_string(),
        revision: 0,
    };
    row.check()?;
    Ok(row)
}

/// The partition of `instrument_id`'s rows on `market` for `date_iso`, below the `open_auction`
/// dataset: the quotes' segments (module doc, "Layout").
///
/// # Errors
///
/// As [`quotes_partition`].
pub fn open_auction_partition(
    market: MarketId,
    date_iso: &str,
    instrument_id: &str,
    buckets: u16,
) -> Result<String, StreamError> {
    quotes_partition(market, date_iso, instrument_id, buckets)
}

// ── commit units, batches and the writer ─────────────────────────────────────

/// One partition's worth of rows, ready for [`OpenAuctionWriter::commit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenAuctionCommitUnit {
    /// Partition relative to the dataset ([`open_auction_partition`]).
    pub partition: String,
    /// New rows, sorted by `(instrument_id, ts_ns, revision)`.
    pub rows: Vec<OpenAuctionRow>,
    /// Upstream provenance: the TR, the session date and the id spelling.
    pub source_revisions: Vec<String>,
}

impl OpenAuctionCommitUnit {
    /// Rows in the unit.
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
}

/// Groups rows into one unit per partition of `session`, each sorted by the commit key.
///
/// # Errors
///
/// A row that cannot be placed in a partition.
pub fn open_auction_commit_units(
    rows: Vec<OpenAuctionRow>,
    session: &SessionSpec,
    buckets: u16,
) -> Result<Vec<OpenAuctionCommitUnit>, StreamError> {
    let date = session.date_iso();
    let mut groups: BTreeMap<String, Vec<OpenAuctionRow>> = BTreeMap::new();
    for row in rows {
        let partition =
            open_auction_partition(session.market(), date, &row.instrument_id, buckets)?;
        groups.entry(partition).or_default().push(row);
    }
    let mut source_revisions = vec![
        format!("{OPEN_AUCTION_SOURCE_ID}:{KR_BOOK_TR}:{date}"),
        stock_symbol::id_scheme_marker(stock_feed::IdScheme::Raw.code()),
    ];
    source_revisions.sort();
    Ok(groups
        .into_iter()
        .map(|(partition, mut rows)| {
            rows.sort_by_key(OpenAuctionRow::key);
            OpenAuctionCommitUnit {
                partition,
                rows,
                source_revisions: source_revisions.clone(),
            }
        })
        .collect())
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a OpenAuctionRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut instrument = Vec::with_capacity(count);
    let mut market = Vec::with_capacity(count);
    let mut ts = Vec::with_capacity(count);
    let mut state = Vec::with_capacity(count);
    let mut price = Vec::with_capacity(count);
    let mut volume = Vec::with_capacity(count);
    let mut book_at = Vec::with_capacity(count);
    let mut raw: [Vec<Option<String>>; 7] = Default::default();
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        instrument.push(row.instrument_id.clone());
        market.push(row.market.clone());
        ts.push(row.ts_ns);
        state.push(row.state.code());
        price.push(row.expected_price);
        volume.push(row.expected_volume);
        book_at.push(row.book_at_ns);
        for (column, value) in raw.iter_mut().zip([
            &row.antc_cnpr,
            &row.antc_vol,
            &row.antc_cntg_vrss,
            &row.antc_cntg_vrss_sign,
            &row.antc_mkop_cls_code,
            &row.stck_sdpr,
            &row.aspr_acpt_hour,
        ]) {
            column.push(value.clone());
        }
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source.push(row.source_id.clone());
        revision.push(row.revision);
    }
    let mut columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(instrument)),
        Arc::new(StringArray::from(market)),
        Arc::new(Int64Array::from(ts)),
        Arc::new(StringArray::from(state)),
        Arc::new(Int64Array::from(price)),
        Arc::new(Int64Array::from(volume)),
        Arc::new(Int64Array::from(book_at)),
    ];
    for column in raw {
        columns.push(Arc::new(StringArray::from(column)));
    }
    columns.extend([
        Arc::new(Int64Array::from(available)) as ArrayRef,
        Arc::new(Int64Array::from(ingested)) as ArrayRef,
        Arc::new(StringArray::from(source)) as ArrayRef,
        Arc::new(UInt32Array::from(revision)) as ArrayRef,
    ]);
    Ok(RecordBatch::try_new(
        Arc::new(open_auction_schema_v1()),
        columns,
    )?)
}

fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<OpenAuctionRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
        kind: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::OpenAuctionRow {
                reason: format!("committed batch has no {kind} column {name:?}"),
            })
    }
    let text = |array: &StringArray, index: usize| {
        (!array.is_null(index)).then(|| array.value(index).to_string())
    };
    let int =
        |array: &Int64Array, index: usize| (!array.is_null(index)).then(|| array.value(index));
    let instrument = column::<StringArray>(batch, "instrument_id", "Utf8")?;
    let market = column::<StringArray>(batch, "market", "Utf8")?;
    let ts = column::<Int64Array>(batch, "ts_ns", "Int64")?;
    let state = column::<StringArray>(batch, "state", "Utf8")?;
    let price = column::<Int64Array>(batch, "expected_price", "Int64")?;
    let volume = column::<Int64Array>(batch, "expected_volume", "Int64")?;
    let book_at = column::<Int64Array>(batch, "book_at_ns", "Int64")?;
    let antc_cnpr = column::<StringArray>(batch, "antc_cnpr", "Utf8")?;
    let antc_vol = column::<StringArray>(batch, "antc_vol", "Utf8")?;
    let vrss = column::<StringArray>(batch, "antc_cntg_vrss", "Utf8")?;
    let sign = column::<StringArray>(batch, "antc_cntg_vrss_sign", "Utf8")?;
    let mkop = column::<StringArray>(batch, "antc_mkop_cls_code", "Utf8")?;
    let sdpr = column::<StringArray>(batch, "stck_sdpr", "Utf8")?;
    let hour = column::<StringArray>(batch, "aspr_acpt_hour", "Utf8")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns", "Int64")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns", "Int64")?;
    let source = column::<StringArray>(batch, "source_id", "Utf8")?;
    let revision = column::<UInt32Array>(batch, "revision", "UInt32")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let row = OpenAuctionRow {
            instrument_id: instrument.value(index).to_string(),
            market: market.value(index).to_string(),
            ts_ns: ts.value(index),
            state: OpenAuctionState::from_code(state.value(index))?,
            expected_price: int(price, index),
            expected_volume: int(volume, index),
            book_at_ns: int(book_at, index),
            antc_cnpr: text(antc_cnpr, index),
            antc_vol: text(antc_vol, index),
            antc_cntg_vrss: text(vrss, index),
            antc_cntg_vrss_sign: text(sign, index),
            antc_mkop_cls_code: text(mkop, index),
            stck_sdpr: text(sdpr, index),
            aspr_acpt_hour: text(hour, index),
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

/// One committed generation of an `open_auction` partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedOpenAuction {
    /// Generation that was read.
    pub generation: u64,
    /// Instant the generation manifest was committed.
    pub committed_at_ns: i64,
    /// Upstream provenance recorded in the manifest.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified, in manifest order.
    pub rows: Vec<OpenAuctionRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of an `open_auction` partition. `Ok(None)` = nothing committed
/// there (no `CURRENT`). Another schema is refused, and every row is checked against the row
/// contract.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract.
pub fn read_committed_open_auction(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedOpenAuction>, StreamError> {
    let partition_dir = layout::partition_dir(root, OPEN_AUCTION_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, OPEN_AUCTION_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(root, OPEN_AUCTION_DATASET, partition, outcome.generation)?;
    if manifest.schema_version() != OPEN_AUCTION_V1 {
        return Err(StreamError::OpenAuctionRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads {OPEN_AUCTION_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedOpenAuction {
        generation: outcome.generation,
        committed_at_ns: manifest.committed_at_ns(),
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

#[derive(Debug, Default)]
struct OpenAuctionPartition {
    generation: u64,
    rows: BTreeMap<(String, i64, u32), OpenAuctionRow>,
    source_revisions: BTreeSet<String>,
}

/// Commits [`OpenAuctionCommitUnit`]s, holding each partition's whole day (the `LakeWriter`
/// rules: a generation is a snapshot, seeded from the committed one on first touch; a published
/// revision is never overwritten — the same row again is a no-op, a different one under its key
/// is appended as the next revision). Synchronous `std::fs`: the caller keeps it off the reactor
/// thread.
#[derive(Debug)]
pub struct OpenAuctionWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, OpenAuctionPartition>,
    promotions: u64,
}

impl OpenAuctionWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> OpenAuctionWriter {
        OpenAuctionWriter {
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
    /// A row that breaks the contract, a partially readable committed generation, a lake
    /// failure.
    pub fn commit(
        &mut self,
        unit: &OpenAuctionCommitUnit,
    ) -> Result<GenerationManifest, StreamError> {
        self.load(&unit.partition)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::OpenAuctionRow {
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
                            (row.instrument_id.clone(), row.ts_ns, 0)
                                ..=(row.instrument_id.clone(), row.ts_ns, u32::MAX),
                        )
                        .map(|((_, _, revision), _)| *revision)
                        .next_back()
                        .map_or(row.revision, |top| top.saturating_add(1));
                    let promoted = OpenAuctionRow {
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
            dataset: OPEN_AUCTION_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: OPEN_AUCTION_V1,
            key_columns: &OPEN_AUCTION_COMMIT_KEY,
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
        let mut state = OpenAuctionPartition::default();
        if let Some(committed) = read_committed_open_auction(&self.root, partition)? {
            if !committed.quarantined.is_empty() {
                return Err(StreamError::OpenAuctionRow {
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

/// The expected-price poll's health, as the tape publishes it (`TapeView::open_auction`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OpenAuctionView {
    /// Instruments the last cycle was asked for (`held_due`, then `pre_open_due`).
    pub targets: usize,
    /// Cycles run inside the window, this session.
    pub cycles: u64,
    /// Calls answered, this session.
    pub polls: u64,
    /// Calls that failed (no row written), this session.
    pub failed: u64,
    /// Answers stating a price ([`OpenAuctionState::Estimate`]), this session.
    pub estimates: u64,
    /// Answers stating none (zero, absent or not numeric), this session.
    pub no_estimate: u64,
    /// Targets the last cycle left unasked at its deadline.
    pub left: usize,
    /// Up to five instruments whose last call failed, with the error.
    pub errors: Vec<String>,
}

impl OpenAuctionView {
    /// Another tape's counts added (two keys, `crate::tape::merge_views`).
    pub fn merge(&mut self, other: &OpenAuctionView) {
        self.targets += other.targets;
        self.cycles += other.cycles;
        self.polls += other.polls;
        self.failed += other.failed;
        self.estimates += other.estimates;
        self.no_estimate += other.no_estimate;
        self.left += other.left;
        for error in &other.errors {
            if self.errors.len() < 5 {
                self.errors.push(error.clone());
            }
        }
    }
}

/// The expected-price poll of one tape (module doc), held by `crate::tape::Tape`.
#[derive(Debug, Default)]
pub struct OpenAuctionPoll {
    view: OpenAuctionView,
    /// Per instrument, the last call's error.
    failing: BTreeMap<String, String>,
}

impl OpenAuctionPoll {
    /// Health so far.
    pub fn view(&self) -> &OpenAuctionView {
        &self.view
    }

    /// One cycle: each `held_due` target of `targets` asked once, in order, then each
    /// `pre_open_due` one (OVERHAUL-1103 D10), until `deadline`. A
    /// failed call is the instrument's — counted, no row — and the cycle goes on.
    ///
    /// # Errors
    ///
    /// A clock that cannot be read or a row that cannot be placed.
    pub async fn cycle<A: QuoteApi>(
        &mut self,
        api: &mut A,
        session: &SessionSpec,
        buckets: u16,
        targets: &[TapeTarget],
        deadline: tokio::time::Instant,
    ) -> Result<Vec<OpenAuctionCommitUnit>, StreamError> {
        // The lots and working orders, then the candidates seated for the morning batch
        // (OVERHAUL-1103 D10: the gap check re-plans them on this price).
        let due = crate::nxt::due_targets(targets);
        let mut rows = Vec::with_capacity(due.len());
        let mut left = 0;
        for target in &due {
            if tokio::time::Instant::now() >= deadline {
                left += 1;
                continue;
            }
            let instrument = target.instrument_id.as_str();
            let answer = api
                .get(
                    KR_BOOK_PATH,
                    KR_BOOK_TR,
                    &[
                        ("FID_COND_MRKT_DIV_CODE", "J"),
                        ("FID_INPUT_ISCD", instrument),
                    ],
                )
                .await;
            match answer {
                Ok(body) => {
                    let row = parse_kr_open_auction(&body, instrument, session, api.now_ns()?)?;
                    self.view.polls += 1;
                    if row.state == OpenAuctionState::Estimate {
                        self.view.estimates += 1;
                    } else {
                        self.view.no_estimate += 1;
                    }
                    self.failing.remove(instrument);
                    rows.push(row);
                }
                Err(error) => {
                    self.view.failed += 1;
                    tracing::warn!(instrument, error = %error, "open auction poll failed");
                    self.failing
                        .insert(instrument.to_string(), error.to_string());
                }
            }
        }
        let wanted: BTreeSet<&str> = due
            .iter()
            .map(|target| target.instrument_id.as_str())
            .collect();
        self.failing
            .retain(|instrument, _| wanted.contains(instrument.as_str()));
        self.view.cycles += 1;
        self.view.targets = due.len();
        self.view.left = left;
        self.view.errors = self
            .failing
            .iter()
            .map(|(instrument, error)| format!("{instrument}: {error}"))
            .take(5)
            .collect();
        open_auction_commit_units(rows, session, buckets)
    }
}
