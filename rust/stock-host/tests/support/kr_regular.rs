//! KR `regular_session_values.v1` rows as a fixture: the KR kernels' regular-session day of a
//! session from the KRX after-market's first (2026-09-14, owner decision 2026-10-12), committed
//! into a canonical lake the way `scripts/ops/kr_regular_session_values.py --evening` commits
//! them (`REGULAR_MINUTES`, no daily bar yet), and read by `stock_lake::regular_session_values`.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::{
    KRX_AFTER_MARKET_FIRST_SESSION, RegularSessionValueRow, regular_session_value_id,
    regular_session_values_batch,
};
use stock_lake::commit::{CommitRequest, commit_partition};

/// The producer's source id and rule (`stock_data::volume_basis`).
const SOURCE: &str = "kr_kernel_day";
const RULE: &str = "kr-kernel-day.2026-10-12.1";

/// One regular-session day: `(ticker, session, completion, regular volume, staged)` — the
/// session's completion (`occurred_at_ns`, on the session's KST date) and the instant the
/// producer staged it (`available_at_ns` = `ingested_at_ns`; the book admits it 120 s on —
/// `stock_lake::regular_session_values::REGULAR_SESSION_ADMISSION_DELAY_NS`).
pub type Day<'a> = (&'a str, NaiveDate, i64, i64, i64);

/// Commits `days` under the canonical lake `lake` as KR `regular_session_values` rows, revision
/// 0 — one partition per session year, each its first generation — and returns each partition
/// with the generation committed.
pub fn commit(lake: &Path, days: &[Day<'_>]) -> Vec<(String, u64)> {
    let first: NaiveDate = KRX_AFTER_MARKET_FIRST_SESSION.parse().expect("an ISO date");
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch");
    let ids: Vec<String> = days
        .iter()
        .map(|(ticker, session, ..)| {
            regular_session_value_id(SOURCE, "KR", ticker, &session.to_string(), 0)
        })
        .collect();
    let mut years: BTreeMap<i32, Vec<RegularSessionValueRow<'_>>> = BTreeMap::new();
    for ((ticker, session, completed, volume, staged), id) in days.iter().zip(&ids) {
        assert!(
            *session >= first,
            "{ticker} {session}: before {first} the daily bar is the day"
        );
        years
            .entry(session.year())
            .or_default()
            .push(RegularSessionValueRow {
                row_id: id,
                market: "KR",
                instrument_id: ticker,
                id_scheme: "TICKER",
                permanent_id: None,
                session_date: i32::try_from((*session - epoch).num_days()).expect("days"),
                regular_volume: *volume,
                regular_value: None,
                value_scale: 0,
                currency: "KRW",
                derivation: "REGULAR_MINUTES",
                daily_volume: None,
                parts_gap: None,
                regular_minutes: Some(381),
                extended_minutes: Some(240),
                rule: RULE,
                source_id: SOURCE,
                source_revision: "kr-regular-fixture",
                occurred_at_ns: *completed,
                available_at_ns: *staged,
                ingested_at_ns: *staged,
                quality: "HEALTHY",
                revision: 0,
                supersedes: None,
            });
    }
    let lineage: [String; 0] = [];
    years
        .into_iter()
        .map(|(year, rows)| {
            let partition = format!("market=KR/period={year:04}");
            let batches = [regular_session_values_batch(&rows).expect("valid days")];
            let manifest = commit_partition(&CommitRequest {
                root: lake,
                dataset: "regular_session_values",
                partition: &partition,
                batches: &batches,
                schema_version: stock_lake::schema::REGULAR_SESSION_VALUES_V1,
                key_columns: &["row_id"],
                expected_prev: 0,
                writer_id: "kr-regular-fixture",
                source_revisions: &lineage,
                heartbeat_rows: None,
            })
            .expect("committed days");
            (partition, manifest.generation())
        })
        .collect()
}
