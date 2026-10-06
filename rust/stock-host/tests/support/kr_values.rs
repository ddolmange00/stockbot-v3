//! KR `daily_values.v1` rows as a fixture: the official traded value of a
//! session the KRX board states (`ACC_TRDVAL`, basis `KRX_ONLY`, KRW) beside a
//! daily bar that carries none, committed into a canonical lake the way
//! `scripts/ops/backfill_kr_values.py` commits them, and the book that reads
//! them (`stock_lake::daily_values`).
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::{DailyValueRow, daily_value_id, daily_values_batch};
use stock_domain::market::MarketId;
use stock_host::composition::daily_values::{DAILY_VALUE_ADMISSION_DELAY_NS, DailyValueBook};
use stock_lake::commit::{CommitRequest, commit_partition};

/// The board's source id.
const SOURCE: &str = "krx_openapi";

/// One value observed beside a KR bar: `(ticker, session, krw, knowable,
/// revision)` — knowable at that instant: staged (`ingested_at_ns`) the
/// admission grace before it, fetched (`available_at_ns`) at staging.
pub type Observed<'a> = (&'a str, NaiveDate, i64, i64, u32);

/// The session's completion: 15:30 KST of `day`.
fn completed(day: NaiveDate) -> i64 {
    day.and_hms_opt(6, 30, 0)
        .expect("15:30 KST")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("ns")
}

/// Commits `observed` under the canonical lake `lake` as KR `daily_values`
/// rows — one partition per session year, each at `expected_prev` — and
/// returns each partition with the generation committed. A revision above 0
/// restates the one below it.
pub fn commit(lake: &Path, observed: &[Observed<'_>], expected_prev: u64) -> Vec<(String, u64)> {
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch");
    let ids: Vec<(String, Option<String>)> = observed
        .iter()
        .map(|(ticker, day, _, _, revision)| {
            let id = |revision: u32| {
                daily_value_id(
                    SOURCE,
                    "KR",
                    ticker,
                    &day.to_string(),
                    "TRADED_VALUE",
                    revision,
                )
            };
            (id(*revision), revision.checked_sub(1).map(id))
        })
        .collect();
    let mut years: BTreeMap<i32, Vec<DailyValueRow<'_>>> = BTreeMap::new();
    for ((ticker, day, krw, knowable, revision), (id, supersedes)) in observed.iter().zip(&ids) {
        let staged = *knowable - DAILY_VALUE_ADMISSION_DELAY_NS;
        assert!(
            staged >= completed(*day),
            "a value is staged after its session completed"
        );
        years.entry(day.year()).or_default().push(DailyValueRow {
            value_id: id,
            market: "KR",
            instrument_id: ticker,
            id_scheme: "TICKER",
            permanent_id: None,
            session_date: i32::try_from((*day - epoch).num_days()).expect("days"),
            metric_id: "TRADED_VALUE",
            source_metric_id: "ACC_TRDVAL",
            value_raw: *krw,
            value_scale: 0,
            currency: "KRW",
            basis: "KRX_ONLY",
            volume: None,
            source_id: SOURCE,
            source_revision: "krx_openapi:kr-values-fixture",
            occurred_at_ns: completed(*day),
            available_at_ns: staged,
            ingested_at_ns: staged,
            quality: "HEALTHY",
            revision: *revision,
            supersedes: supersedes.as_deref(),
        });
    }
    let lineage: [String; 0] = [];
    years
        .into_iter()
        .map(|(year, rows)| {
            let partition = format!("market=KR/period={year:04}");
            let batches = [daily_values_batch(&rows).expect("valid values")];
            let manifest = commit_partition(&CommitRequest {
                root: lake,
                dataset: "daily_values",
                partition: &partition,
                batches: &batches,
                schema_version: stock_lake::schema::DAILY_VALUES_V1,
                key_columns: &["value_id"],
                expected_prev,
                writer_id: "kr-values-fixture",
                source_revisions: &lineage,
                heartbeat_rows: None,
            })
            .expect("committed values");
            (partition, manifest.generation())
        })
        .collect()
}

/// The book of the KR values under `lake`, read.
pub fn book(lake: &Path) -> DailyValueBook {
    let mut values = DailyValueBook::from_lake(Some(lake.to_path_buf()));
    values.refresh(&[MarketId::Kr]).expect("read");
    values
}
