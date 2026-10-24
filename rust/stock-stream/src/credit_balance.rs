//! The daily per-stock margin balances (SB-64, lead 46 2026-10-13: "생산자가 없으면 만든다"):
//! KIS `FHPST04760000` daily-credit-balance for every KR universe name, once a day after the
//! close, into the lake's `credit_balance.v1` (`stock_lake::schema::credit_balance_schema_v1`).
//! The runner's `margin_balance_change_pct` record row and the company report's 수급 section read
//! it.
//!
//! # The call
//!
//! `FID_COND_MRKT_DIV_CODE=J`, `FID_COND_SCR_DIV_CODE=20476`, `FID_INPUT_ISCD=<ticker>`,
//! `FID_INPUT_DATE_1=<settlement date YYYYMMDD>` (`stockbot/markets/kr/sources/kis_research_axes.py`,
//! measured 2026-08-02 on 005930): up to 30 rows, newest first, the newest trade date two
//! sessions before the settlement date asked — the source's lag, stated on every row as
//! `basis` = [`CREDIT_BASIS`]. The margin loan is `whol_loan_*` (`rmnd_rate` the outstanding
//! rate, `gvrt` the offer rate — the parser's measured mapping, never swapped), the stock loan
//! `whol_stln_*`. A failed call writes no row and the sweep goes on.
//!
//! # The rows
//!
//! One per ticker and `deal_date`, partition `market=KR/period=<YYYY-MM>` of the trade date. A
//! day's re-fetch of a row equal to the latest revision of its (ticker, trade date) writes
//! nothing; a changed one is appended as the next revision — a published row is never
//! overwritten.
//!
//! Each commit rewrites its month: the generation it supersedes is collected a
//! day later ([`collect_superseded`], [`CREDIT_GC_GRACE_NS`]), so a month holds
//! its current generation and at most a day's predecessor.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, Date32Array, Int64Array, RecordBatch, StringArray, UInt32Array,
};
use chrono::{Datelike, NaiveDate};
use serde::Serialize;
use serde_json::Value;
use stock_domain::lake::canonical_partition_segment;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcRequest, gc};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::{CREDIT_BALANCE_DATASET, CREDIT_BALANCE_V1, credit_balance_schema_v1};

use crate::error::StreamError;
use crate::tape::{QuoteApi, TAPE_SOURCE_ID};

/// `(path, tr_id)` of the call (module doc).
pub const CREDIT_BALANCE_ENDPOINT: (&str, &str) = (
    "/uapi/domestic-stock/v1/quotations/daily-credit-balance",
    "FHPST04760000",
);
/// The call's screen code.
pub const CREDIT_SCREEN_CODE: &str = "20476";
/// `basis` of every row: asked by settlement date, the newest trade date two sessions back.
pub const CREDIT_BASIS: &str = "SETTLEMENT_T2";
/// The commit key.
pub const CREDIT_BALANCE_COMMIT_KEY: [&str; 3] = ["instrument_id", "deal_date", "revision"];
/// How long a superseded `credit_balance` generation is kept (module doc, "The rows"): a day,
/// so a reader that resolved the previous day's generation finishes on it.
pub const CREDIT_GC_GRACE_NS: i64 = 24 * 3_600 * 1_000_000_000;
/// The rows' `source_id`: the KIS REST client's.
pub const CREDIT_BALANCE_SOURCE_ID: &str = TAPE_SOURCE_ID;

/// One row of `credit_balance.v1` (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditBalanceRow {
    /// `KR`.
    pub market: String,
    /// The KRX ticker asked (`FID_INPUT_ISCD`).
    pub instrument_id: String,
    /// The trade date the balances are of (`deal_date`).
    pub deal_date: NaiveDate,
    /// The settlement date the row states (`stlm_date`); `None` = blank.
    pub settlement_date: Option<NaiveDate>,
    /// [`CREDIT_BASIS`].
    pub basis: String,
    /// The close of `deal_date` (`stck_prpr`), KRW.
    pub close: Option<i64>,
    /// Margin loan: new shares (`whol_loan_new_stcn`).
    pub loan_new_qty: Option<i64>,
    /// Margin loan: redeemed shares (`whol_loan_rdmp_stcn`).
    pub loan_redeem_qty: Option<i64>,
    /// Margin loan: outstanding shares (`whol_loan_rmnd_stcn`).
    pub loan_balance_qty: Option<i64>,
    /// Margin loan: new amount as answered (`whol_loan_new_amt`; its unit is the source's).
    pub loan_new_amount: Option<i64>,
    /// Margin loan: redeemed amount as answered (`whol_loan_rdmp_amt`).
    pub loan_redeem_amount: Option<i64>,
    /// Margin loan: outstanding amount as answered (`whol_loan_rmnd_amt`).
    pub loan_balance_amount: Option<i64>,
    /// Margin loan: outstanding rate, verbatim (`whol_loan_rmnd_rate`).
    pub loan_balance_rate: Option<String>,
    /// Margin loan: offer rate, verbatim (`whol_loan_gvrt`).
    pub loan_offer_rate: Option<String>,
    /// Stock loan: new shares (`whol_stln_new_stcn`).
    pub short_loan_new_qty: Option<i64>,
    /// Stock loan: redeemed shares (`whol_stln_rdmp_stcn`).
    pub short_loan_redeem_qty: Option<i64>,
    /// Stock loan: outstanding shares (`whol_stln_rmnd_stcn`).
    pub short_loan_balance_qty: Option<i64>,
    /// Stock loan: outstanding rate, verbatim (`whol_stln_rmnd_rate`).
    pub short_loan_balance_rate: Option<String>,
    /// Stock loan: offer rate, verbatim (`whol_stln_gvrt`).
    pub short_loan_offer_rate: Option<String>,
    /// The settlement date asked (`FID_INPUT_DATE_1`).
    pub request_date: NaiveDate,
    /// The answer's receipt: when the row became knowable here.
    pub pit_available_at_ns: i64,
    /// When the row was ingested.
    pub ingested_at_ns: i64,
    /// [`CREDIT_BALANCE_SOURCE_ID`].
    pub source_id: String,
    /// 0, then one more per restatement of (ticker, trade date).
    pub revision: u32,
}

impl CreditBalanceRow {
    /// The commit key.
    pub fn key(&self) -> (String, NaiveDate, u32) {
        (self.instrument_id.clone(), self.deal_date, self.revision)
    }

    /// Whether `other` states the same balances (its receipt, request and revision aside).
    pub fn same_observation(&self, other: &CreditBalanceRow) -> bool {
        let content = |row: &CreditBalanceRow| CreditBalanceRow {
            request_date: NaiveDate::MIN,
            pit_available_at_ns: 0,
            ingested_at_ns: 0,
            revision: 0,
            ..row.clone()
        };
        content(self) == content(other)
    }

    /// The row contract: a KR ticker, the basis, a receipt.
    fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: String| Err(StreamError::CreditBalanceRow { reason });
        if self.market != "KR" {
            return refuse(format!(
                "{}: market {} is not KR",
                self.instrument_id, self.market
            ));
        }
        if self.instrument_id.trim().is_empty() {
            return refuse("a row without a ticker".to_owned());
        }
        if self.basis != CREDIT_BASIS {
            return refuse(format!("{}: basis {}", self.instrument_id, self.basis));
        }
        if self.pit_available_at_ns <= 0 || self.ingested_at_ns < self.pit_available_at_ns {
            return refuse(format!(
                "{} {}: receipt {} / ingestion {}",
                self.instrument_id, self.deal_date, self.pit_available_at_ns, self.ingested_at_ns
            ));
        }
        Ok(())
    }
}

/// `YYYYMMDD` of a KIS date field; `None` for a blank or unreadable one.
fn kis_date(line: &Value, key: &str) -> Option<NaiveDate> {
    let text = line.get(key)?.as_str()?.trim();
    NaiveDate::parse_from_str(text, "%Y%m%d").ok()
}

/// A KIS integer field as answered (`,` dropped); `None` for a blank or unreadable one, never 0.
fn kis_int(line: &Value, key: &str) -> Option<i64> {
    let text = line.get(key)?.as_str()?.trim().replace(',', "");
    if text.is_empty() {
        return None;
    }
    text.parse::<i64>().ok().or_else(|| {
        text.parse::<f64>()
            .ok()
            .filter(|value| value.is_finite() && value.fract() == 0.0)
            .map(|value| value as i64)
    })
}

/// A KIS field verbatim (trimmed); `None` for a blank one.
fn kis_text(line: &Value, key: &str) -> Option<String> {
    let text = line.get(key)?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The rows of one answer (`body` = the `rt_cd == "0"` body) for `ticker` asked at
/// `request_date`, received at `received_ns`: one per `output` line with a trade date. `Err` =
/// the answer has no `output` list.
pub fn parse_credit_answer(
    ticker: &str,
    body: &Value,
    request_date: NaiveDate,
    received_ns: i64,
) -> Result<Vec<CreditBalanceRow>, String> {
    let lines = body
        .get("output")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{ticker}: the answer has no output list"))?;
    let mut rows = Vec::with_capacity(lines.len());
    for line in lines {
        let Some(deal_date) = kis_date(line, "deal_date") else {
            continue;
        };
        rows.push(CreditBalanceRow {
            market: "KR".to_owned(),
            instrument_id: ticker.to_owned(),
            deal_date,
            settlement_date: kis_date(line, "stlm_date"),
            basis: CREDIT_BASIS.to_owned(),
            close: kis_int(line, "stck_prpr"),
            loan_new_qty: kis_int(line, "whol_loan_new_stcn"),
            loan_redeem_qty: kis_int(line, "whol_loan_rdmp_stcn"),
            loan_balance_qty: kis_int(line, "whol_loan_rmnd_stcn"),
            loan_new_amount: kis_int(line, "whol_loan_new_amt"),
            loan_redeem_amount: kis_int(line, "whol_loan_rdmp_amt"),
            loan_balance_amount: kis_int(line, "whol_loan_rmnd_amt"),
            loan_balance_rate: kis_text(line, "whol_loan_rmnd_rate"),
            loan_offer_rate: kis_text(line, "whol_loan_gvrt"),
            short_loan_new_qty: kis_int(line, "whol_stln_new_stcn"),
            short_loan_redeem_qty: kis_int(line, "whol_stln_rdmp_stcn"),
            short_loan_balance_qty: kis_int(line, "whol_stln_rmnd_stcn"),
            short_loan_balance_rate: kis_text(line, "whol_stln_rmnd_rate"),
            short_loan_offer_rate: kis_text(line, "whol_stln_gvrt"),
            request_date,
            pit_available_at_ns: received_ns,
            ingested_at_ns: received_ns,
            source_id: CREDIT_BALANCE_SOURCE_ID.to_owned(),
            revision: 0,
        });
    }
    Ok(rows)
}

/// `market=KR/period=<YYYY-MM>` of `deal_date`.
pub fn credit_balance_partition(deal_date: NaiveDate) -> String {
    canonical_partition_segment("KR", &deal_date.format("%Y-%m").to_string())
}

/// 1970-01-01 counted from the common era's day 1 (`Date32`'s zero).
const UNIX_EPOCH_DAY_FROM_CE: i32 = 719_163;

fn date32(day: NaiveDate) -> i32 {
    day.num_days_from_ce() - UNIX_EPOCH_DAY_FROM_CE
}

fn from_date32(days: i32) -> Result<NaiveDate, StreamError> {
    days.checked_add(UNIX_EPOCH_DAY_FROM_CE)
        .and_then(NaiveDate::from_num_days_from_ce_opt)
        .ok_or_else(|| StreamError::CreditBalanceRow {
            reason: format!("Date32 {days} is no date"),
        })
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a CreditBalanceRow>,
) -> Result<RecordBatch, StreamError> {
    let rows: Vec<&CreditBalanceRow> = rows.collect();
    for row in &rows {
        row.check()?;
    }
    let text = |f: fn(&CreditBalanceRow) -> Option<String>| -> ArrayRef {
        Arc::new(StringArray::from(
            rows.iter().copied().map(f).collect::<Vec<_>>(),
        ))
    };
    let int = |f: fn(&CreditBalanceRow) -> Option<i64>| -> ArrayRef {
        Arc::new(Int64Array::from(
            rows.iter().copied().map(f).collect::<Vec<_>>(),
        ))
    };
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(
            rows.iter().map(|r| r.market.clone()).collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            rows.iter()
                .map(|r| r.instrument_id.clone())
                .collect::<Vec<_>>(),
        )),
        Arc::new(Date32Array::from(
            rows.iter().map(|r| date32(r.deal_date)).collect::<Vec<_>>(),
        )),
        Arc::new(Date32Array::from(
            rows.iter()
                .map(|r| r.settlement_date.map(date32))
                .collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            rows.iter().map(|r| r.basis.clone()).collect::<Vec<_>>(),
        )),
        int(|r| r.close),
        int(|r| r.loan_new_qty),
        int(|r| r.loan_redeem_qty),
        int(|r| r.loan_balance_qty),
        int(|r| r.loan_new_amount),
        int(|r| r.loan_redeem_amount),
        int(|r| r.loan_balance_amount),
        text(|r| r.loan_balance_rate.clone()),
        text(|r| r.loan_offer_rate.clone()),
        int(|r| r.short_loan_new_qty),
        int(|r| r.short_loan_redeem_qty),
        int(|r| r.short_loan_balance_qty),
        text(|r| r.short_loan_balance_rate.clone()),
        text(|r| r.short_loan_offer_rate.clone()),
        Arc::new(Date32Array::from(
            rows.iter()
                .map(|r| date32(r.request_date))
                .collect::<Vec<_>>(),
        )),
        Arc::new(Int64Array::from(
            rows.iter()
                .map(|r| r.pit_available_at_ns)
                .collect::<Vec<_>>(),
        )),
        Arc::new(Int64Array::from(
            rows.iter().map(|r| r.ingested_at_ns).collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            rows.iter().map(|r| r.source_id.clone()).collect::<Vec<_>>(),
        )),
        Arc::new(UInt32Array::from(
            rows.iter().map(|r| r.revision).collect::<Vec<_>>(),
        )),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(credit_balance_schema_v1()),
        columns,
    )?)
}

/// The rows of a committed batch, each checked against the row contract.
///
/// # Errors
///
/// A missing column or a row that breaks the contract.
pub fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<CreditBalanceRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::CreditBalanceRow {
                reason: format!("committed batch has no column {name:?} of its type"),
            })
    }
    let texts = |name: &str| column::<StringArray>(batch, name);
    let ints = |name: &str| column::<Int64Array>(batch, name);
    let dates = |name: &str| column::<Date32Array>(batch, name);
    let text =
        |array: &StringArray, i: usize| (!array.is_null(i)).then(|| array.value(i).to_owned());
    let int = |array: &Int64Array, i: usize| (!array.is_null(i)).then(|| array.value(i));
    let (market, id, deal, settle, basis) = (
        texts("market")?,
        texts("instrument_id")?,
        dates("deal_date")?,
        dates("settlement_date")?,
        texts("basis")?,
    );
    let (close, ln, lr, lb, lna, lra, lba) = (
        ints("close")?,
        ints("loan_new_qty")?,
        ints("loan_redeem_qty")?,
        ints("loan_balance_qty")?,
        ints("loan_new_amount")?,
        ints("loan_redeem_amount")?,
        ints("loan_balance_amount")?,
    );
    let (lbr, lor, sn, sr, sb, sbr, sor) = (
        texts("loan_balance_rate")?,
        texts("loan_offer_rate")?,
        ints("short_loan_new_qty")?,
        ints("short_loan_redeem_qty")?,
        ints("short_loan_balance_qty")?,
        texts("short_loan_balance_rate")?,
        texts("short_loan_offer_rate")?,
    );
    let (request, available, ingested, source) = (
        dates("request_date")?,
        ints("pit_available_at_ns")?,
        ints("ingested_at_ns")?,
        texts("source_id")?,
    );
    let revision = column::<UInt32Array>(batch, "revision")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        let row = CreditBalanceRow {
            market: market.value(i).to_owned(),
            instrument_id: id.value(i).to_owned(),
            deal_date: from_date32(deal.value(i))?,
            settlement_date: if settle.is_null(i) {
                None
            } else {
                Some(from_date32(settle.value(i))?)
            },
            basis: basis.value(i).to_owned(),
            close: int(close, i),
            loan_new_qty: int(ln, i),
            loan_redeem_qty: int(lr, i),
            loan_balance_qty: int(lb, i),
            loan_new_amount: int(lna, i),
            loan_redeem_amount: int(lra, i),
            loan_balance_amount: int(lba, i),
            loan_balance_rate: text(lbr, i),
            loan_offer_rate: text(lor, i),
            short_loan_new_qty: int(sn, i),
            short_loan_redeem_qty: int(sr, i),
            short_loan_balance_qty: int(sb, i),
            short_loan_balance_rate: text(sbr, i),
            short_loan_offer_rate: text(sor, i),
            request_date: from_date32(request.value(i))?,
            pit_available_at_ns: available.value(i),
            ingested_at_ns: ingested.value(i),
            source_id: source.value(i).to_owned(),
            revision: revision.value(i),
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// One committed generation of a `credit_balance` partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedCreditBalances {
    /// Generation that was read.
    pub generation: u64,
    /// Upstream provenance recorded in the manifest.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified.
    pub rows: Vec<CreditBalanceRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of a `credit_balance` partition. `Ok(None)` = nothing committed.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract.
pub fn read_committed_credit_balances(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedCreditBalances>, StreamError> {
    let partition_dir = layout::partition_dir(root, CREDIT_BALANCE_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, CREDIT_BALANCE_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(root, CREDIT_BALANCE_DATASET, partition, outcome.generation)?;
    if manifest.schema_version() != CREDIT_BALANCE_V1 {
        return Err(StreamError::CreditBalanceRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads {CREDIT_BALANCE_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedCreditBalances {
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

type CreditKey = (String, NaiveDate, u32);

#[derive(Debug, Default)]
struct CreditPartition {
    generation: u64,
    rows: BTreeMap<CreditKey, CreditBalanceRow>,
    source_revisions: BTreeSet<String>,
}

/// What [`CreditBalanceWriter::commit`] did to one partition.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CreditCommit {
    /// Rows new to their (ticker, trade date).
    pub new_rows: u64,
    /// Rows that restated a published one, appended as its next revision.
    pub revised: u64,
    /// Rows equal to the latest revision, not written again.
    pub unchanged: u64,
    /// The generation committed; `None` = nothing changed, nothing committed.
    pub generation: Option<u64>,
}

/// Commits a sweep's rows, one snapshot generation per partition (module doc, "The rows").
#[derive(Debug)]
pub struct CreditBalanceWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, CreditPartition>,
}

impl CreditBalanceWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> CreditBalanceWriter {
        CreditBalanceWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            partitions: BTreeMap::new(),
        }
    }

    /// Merges `rows` (of one partition, [`credit_balance_partition`]) and commits the partition
    /// when anything changed; `source_revision` names the call and the date asked.
    ///
    /// # Errors
    ///
    /// A row of another partition or that breaks the contract, a partially readable committed
    /// generation, a lake failure.
    pub fn commit(
        &mut self,
        partition: &str,
        rows: &[CreditBalanceRow],
        source_revision: &str,
    ) -> Result<CreditCommit, StreamError> {
        self.load(partition)?;
        let state =
            self.partitions
                .get_mut(partition)
                .ok_or_else(|| StreamError::CreditBalanceRow {
                    reason: format!("partition {partition} vanished after load"),
                })?;
        let mut report = CreditCommit::default();
        for row in rows {
            row.check()?;
            if credit_balance_partition(row.deal_date) != partition {
                return Err(StreamError::CreditBalanceRow {
                    reason: format!(
                        "{} {} is not of partition {partition}",
                        row.instrument_id, row.deal_date
                    ),
                });
            }
            // The latest revision held of (ticker, trade date): its number and whether it states
            // the same balances.
            let latest = state
                .rows
                .range(
                    (row.instrument_id.clone(), row.deal_date, 0)
                        ..=(row.instrument_id.clone(), row.deal_date, u32::MAX),
                )
                .next_back()
                .map(|(_, held)| (held.revision, held.same_observation(row)));
            let revision = match latest {
                None => {
                    report.new_rows += 1;
                    0
                }
                Some((_, true)) => {
                    report.unchanged += 1;
                    continue;
                }
                Some((top, false)) => {
                    report.revised += 1;
                    top.saturating_add(1)
                }
            };
            let next = CreditBalanceRow {
                revision,
                ..row.clone()
            };
            state.rows.insert(next.key(), next);
        }
        if report.new_rows + report.revised == 0 {
            return Ok(report);
        }
        state.source_revisions.insert(source_revision.to_owned());
        let batches = [rows_to_batch(state.rows.values())?];
        let revisions: Vec<String> = state.source_revisions.iter().cloned().collect();
        let manifest: GenerationManifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: CREDIT_BALANCE_DATASET,
            partition,
            batches: &batches,
            schema_version: CREDIT_BALANCE_V1,
            key_columns: &CREDIT_BALANCE_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        report.generation = Some(state.generation);
        Ok(report)
    }

    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = CreditPartition::default();
        if let Some(committed) = read_committed_credit_balances(&self.root, partition)? {
            if !committed.quarantined.is_empty() {
                return Err(StreamError::CreditBalanceRow {
                    reason: format!(
                        "partition {partition} generation {} has {} unreadable file(s); recover \
                         it before writing into it",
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
        self.partitions.insert(partition.to_owned(), state);
        Ok(())
    }
}

/// One day's sweep, as reported.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CreditSweep {
    /// The settlement date asked (`YYYY-MM-DD`).
    pub request_date: String,
    /// Tickers asked.
    pub asked: u64,
    /// Calls answered with an `output` list.
    pub answered: u64,
    /// Calls that failed (no row written).
    pub failed: u64,
    /// Answers without an `output` list.
    pub empty: u64,
    /// Rows read.
    pub rows: u64,
    /// The newest trade date read (`YYYY-MM-DD`), if any.
    pub newest_deal_date: Option<String>,
    /// The first failures, `ticker: why` (at most 20).
    pub failures: Vec<String>,
}

/// Asks every ticker of `tickers` at `request_date` through `api` (module doc, "The call"): the
/// rows read and the sweep's counts. A failed call is counted and the sweep goes on.
///
/// # Errors
///
/// A clock that cannot be read.
pub async fn sweep<A: QuoteApi>(
    api: &mut A,
    tickers: &[String],
    request_date: NaiveDate,
) -> Result<(Vec<CreditBalanceRow>, CreditSweep), StreamError> {
    let asked_date = request_date.format("%Y%m%d").to_string();
    let mut report = CreditSweep {
        request_date: request_date.to_string(),
        ..CreditSweep::default()
    };
    let mut rows = Vec::new();
    let (path, tr) = CREDIT_BALANCE_ENDPOINT;
    for ticker in tickers {
        report.asked += 1;
        let params = [
            ("FID_COND_MRKT_DIV_CODE", "J"),
            ("FID_COND_SCR_DIV_CODE", CREDIT_SCREEN_CODE),
            ("FID_INPUT_ISCD", ticker.as_str()),
            ("FID_INPUT_DATE_1", asked_date.as_str()),
        ];
        let answered = api.get(path, tr, &params).await;
        let received = api.now_ns()?;
        match answered {
            Err(error) => {
                report.failed += 1;
                if report.failures.len() < 20 {
                    report.failures.push(format!("{ticker}: {}", error.code()));
                }
            }
            Ok(body) => match parse_credit_answer(ticker, &body, request_date, received) {
                Err(why) => {
                    report.empty += 1;
                    if report.failures.len() < 20 {
                        report.failures.push(why);
                    }
                }
                Ok(mut read) => {
                    report.answered += 1;
                    report.rows = report
                        .rows
                        .saturating_add(u64::try_from(read.len()).unwrap_or(u64::MAX));
                    rows.append(&mut read);
                }
            },
        }
    }
    report.newest_deal_date = rows
        .iter()
        .map(|row| row.deal_date)
        .max()
        .map(|d| d.to_string());
    Ok((rows, report))
}

/// Commits `rows` by partition through `writer`; per partition what was done.
///
/// # Errors
///
/// What [`CreditBalanceWriter::commit`] refuses.
pub fn commit_sweep(
    writer: &mut CreditBalanceWriter,
    rows: &[CreditBalanceRow],
    request_date: NaiveDate,
) -> Result<BTreeMap<String, CreditCommit>, StreamError> {
    let mut by_partition: BTreeMap<String, Vec<CreditBalanceRow>> = BTreeMap::new();
    for row in rows {
        by_partition
            .entry(credit_balance_partition(row.deal_date))
            .or_default()
            .push(row.clone());
    }
    let source = format!(
        "{CREDIT_BALANCE_SOURCE_ID}:{}:{}",
        CREDIT_BALANCE_ENDPOINT.1,
        request_date.format("%Y%m%d")
    );
    let mut out = BTreeMap::new();
    for (partition, rows) in by_partition {
        let done = writer.commit(&partition, &rows, &source)?;
        out.insert(partition, done);
    }
    Ok(out)
}

/// What [`collect_superseded`] did to one partition.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CreditGc {
    /// Generations deleted (their manifests tombstoned).
    pub collected: u64,
    /// Superseded generations still inside [`CREDIT_GC_GRACE_NS`].
    pub retained_in_grace: u64,
}

/// Collects the superseded generations of a `credit_balance` partition older than
/// [`CREDIT_GC_GRACE_NS`] at `now_ns` (module doc, "The rows"); the current one is never
/// collected.
///
/// # Errors
///
/// A lake failure.
pub fn collect_superseded(
    root: &Path,
    partition: &str,
    now_ns: i64,
) -> Result<CreditGc, StreamError> {
    let report = gc(&GcRequest {
        root,
        dataset: CREDIT_BALANCE_DATASET,
        partition,
        grace_ns: CREDIT_GC_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        // A quarantined writer's output is evidence: never collected here.
        quarantine_grace_ns: i64::MAX,
        now_ns,
        pinned: &[],
    })?;
    let count = |generations: &[u64]| u64::try_from(generations.len()).unwrap_or(u64::MAX);
    Ok(CreditGc {
        collected: count(&report.collected),
        retained_in_grace: count(&report.retained_in_grace),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("a date")
    }

    fn answer(rows: &[(&str, &str, &str)]) -> Value {
        Value::Object(
            [(
                "output".to_owned(),
                Value::Array(
                    rows.iter()
                        .map(|(deal, balance, rate)| {
                            serde_json::json!({
                                "deal_date": deal, "stlm_date": "20261013",
                                "stck_prpr": "61200", "whol_loan_rmnd_stcn": balance,
                                "whol_loan_rmnd_amt": "1234", "whol_loan_rmnd_rate": rate,
                                "whol_loan_gvrt": "0.12", "whol_stln_rmnd_stcn": "",
                            })
                        })
                        .collect(),
                ),
            )]
            .into_iter()
            .collect(),
        )
    }

    /// The parser keeps the measured mapping, a blank field is `None` (never 0), and a line
    /// without a trade date is no row.
    #[test]
    fn an_answer_reads_as_rows_with_its_lag_stated() {
        let body = answer(&[("20261008", "1,500", "0.35"), ("", "9", "1")]);
        let rows = parse_credit_answer("005930", &body, day("2026-10-13"), 7).expect("an answer");
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.deal_date, day("2026-10-08"));
        assert_eq!(row.settlement_date, Some(day("2026-10-13")));
        assert_eq!(row.basis, CREDIT_BASIS);
        assert_eq!(row.loan_balance_qty, Some(1_500));
        assert_eq!(row.loan_balance_rate.as_deref(), Some("0.35"));
        assert_eq!(row.loan_offer_rate.as_deref(), Some("0.12"));
        assert_eq!(row.short_loan_balance_qty, None);
        assert!(parse_credit_answer("005930", &Value::Null, day("2026-10-13"), 7).is_err());
    }

    /// A day's re-fetch of an unchanged row writes nothing; a changed one is the next revision;
    /// the committed rows read back as written.
    #[test]
    fn a_restated_row_is_the_next_revision_and_an_unchanged_one_nothing() {
        let root = std::env::temp_dir().join(format!(
            "stock-stream-credit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let mut writer = CreditBalanceWriter::new(&root, "credit-test");
        let first = parse_credit_answer(
            "005930",
            &answer(&[("20261008", "1500", "0.35"), ("20261007", "1400", "0.33")]),
            day("2026-10-12"),
            10,
        )
        .expect("rows");
        let done = commit_sweep(&mut writer, &first, day("2026-10-12")).expect("committed");
        let partition = credit_balance_partition(day("2026-10-08"));
        assert_eq!(done[&partition].new_rows, 2);
        // The next day: 10-07 unchanged, 10-08 restated.
        let second = parse_credit_answer(
            "005930",
            &answer(&[("20261008", "1510", "0.35"), ("20261007", "1400", "0.33")]),
            day("2026-10-13"),
            20,
        )
        .expect("rows");
        let done = commit_sweep(&mut writer, &second, day("2026-10-13")).expect("committed");
        assert_eq!(
            (done[&partition].revised, done[&partition].unchanged),
            (1, 1)
        );
        // Again: nothing changes, nothing is committed.
        let done = commit_sweep(&mut writer, &second, day("2026-10-13")).expect("committed");
        assert_eq!(done[&partition].generation, None);
        let read = read_committed_credit_balances(&root, &partition)
            .expect("readable")
            .expect("committed");
        let revisions: Vec<(NaiveDate, u32, Option<i64>)> = read
            .rows
            .iter()
            .map(|row| (row.deal_date, row.revision, row.loan_balance_qty))
            .collect();
        assert_eq!(
            revisions,
            [
                (day("2026-10-07"), 0, Some(1_400)),
                (day("2026-10-08"), 0, Some(1_500)),
                (day("2026-10-08"), 1, Some(1_510)),
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
