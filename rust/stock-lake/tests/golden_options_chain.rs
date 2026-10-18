//! Golden: `options_chain.v1` (DESK-1018 §5.6) — the exchange's daily rows of a KOSPI200
//! session survive a real commit into their month partition and read back (Parquet round trip,
//! the decimals at the row's scale, every blank with its reason), the point-in-time reader takes
//! the highest revision of each observation knowable at the cutoff, and the commit refuses a row
//! in another month's or another source's partition and a blank without its reason.

mod common;

use arrow::array::{ArrayRef, RecordBatch, StringArray};
use common::TempRoot;
use std::sync::Arc;
use stock_domain::canonical::{
    OPTIONS_SOURCE_KRX_DAILY, OptionsChainRow, option_series_id, options_chain_batch,
    options_chain_row_id,
};
use stock_domain::lake::{options_chain_partition, options_chain_partition_segment};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::options_chain::{OPTIONS_CHAIN_ADMISSION_DELAY_NS, generation, read_observations};
use stock_lake::schema;

/// 2026-10-16 as days since the epoch.
const DAY: i32 = 20_742;
/// 2026-10-17 08:20 KST — the next morning's receipt.
const RECEIPT: i64 = 1_792_192_800_000_000_000;
const KRX_REASONS: &str = "ask_raw=NOT_IN_SOURCE;bid_raw=NOT_IN_SOURCE;delta_raw=NOT_IN_SOURCE;\
    gamma_raw=NOT_IN_SOURCE;open_interest_change=NOT_IN_SOURCE;rho_raw=NOT_IN_SOURCE;\
    theoretical_raw=NOT_IN_SOURCE;theta_raw=NOT_IN_SOURCE;vega_raw=NOT_IN_SOURCE";
/// The same with the close, open, high, low and IV blank (an untraded strike).
const UNTRADED_REASONS: &str = "ask_raw=NOT_IN_SOURCE;bid_raw=NOT_IN_SOURCE;close_raw=SOURCE_BLANK;\
    delta_raw=NOT_IN_SOURCE;gamma_raw=NOT_IN_SOURCE;high_raw=SOURCE_BLANK;iv_raw=SOURCE_ZERO;\
    low_raw=SOURCE_BLANK;open_interest_change=NOT_IN_SOURCE;open_raw=SOURCE_BLANK;\
    rho_raw=NOT_IN_SOURCE;theoretical_raw=NOT_IN_SOURCE;theta_raw=NOT_IN_SOURCE;\
    vega_raw=NOT_IN_SOURCE";

fn month() -> String {
    options_chain_partition_segment("KR", "K200", OPTIONS_SOURCE_KRX_DAILY, "2026-10")
}

struct Spec {
    right: &'static str,
    strike: i64,
    close: Option<i64>,
    revision: u32,
    ingested: i64,
}

fn ids(spec: &Spec) -> (String, String, Option<String>) {
    let series = option_series_id("K200", "202611", spec.right, spec.strike);
    let id = |revision| {
        options_chain_row_id(
            OPTIONS_SOURCE_KRX_DAILY,
            &series,
            "2026-10-16",
            None,
            revision,
        )
    };
    let previous = (spec.revision > 0).then(|| id(spec.revision - 1));
    (id(spec.revision), series.clone(), previous)
}

fn batch_of(specs: &[Spec]) -> RecordBatch {
    let ids: Vec<(String, String, Option<String>)> = specs.iter().map(ids).collect();
    let rows: Vec<OptionsChainRow<'_>> = specs
        .iter()
        .zip(&ids)
        .map(|(spec, (id, series, supersedes))| {
            let traded = spec.close.is_some();
            OptionsChainRow {
                row_id: id,
                market: "KR",
                underlying: "K200",
                instrument_id: series,
                expiry_month: "202611",
                right: spec.right,
                strike_milli: spec.strike,
                exchange_code: Some("201WB747"),
                session_date: DAY,
                source_id: OPTIONS_SOURCE_KRX_DAILY,
                observed_at_ns: None,
                decimal_scale: 2,
                close_raw: spec.close,
                open_raw: spec.close,
                high_raw: spec.close.map(|c| c + 50),
                low_raw: spec.close.map(|c| c - 50),
                bid_raw: None,
                ask_raw: None,
                theoretical_raw: None,
                iv_raw: traded.then_some(2_150),
                delta_raw: None,
                gamma_raw: None,
                vega_raw: None,
                theta_raw: None,
                rho_raw: None,
                underlying_raw: Some(74_521),
                volume: Some(if traded { 1_520 } else { 0 }),
                open_interest: Some(8_800),
                open_interest_change: None,
                null_reasons: if traded {
                    KRX_REASONS
                } else {
                    UNTRADED_REASONS
                },
                source_revision: "krx_openapi:20261016:drv/opt_bydd_trd:ab12",
                available_at_ns: RECEIPT,
                ingested_at_ns: spec.ingested,
                quality: "HEALTHY",
                revision: spec.revision,
                supersedes: supersedes.as_deref(),
            }
        })
        .collect();
    options_chain_batch(&rows).expect("batch")
}

fn commit(root: &std::path::Path, batch: RecordBatch, partition: &str) -> Result<(), String> {
    commit_partition(&CommitRequest {
        root,
        dataset: "options_chain",
        partition,
        batches: &[batch],
        schema_version: schema::OPTIONS_CHAIN_V1,
        key_columns: &["row_id"],
        expected_prev: 0,
        writer_id: "golden",
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[test]
fn the_partition_is_the_underlying_the_source_and_the_period() {
    assert_eq!(
        month(),
        "market=KR/underlying=K200/source=krx_open_api/period=2026-10"
    );
    assert_eq!(
        options_chain_partition(MarketId::Kr, "K200", "krx_open_api", "2026-10-16").expect("daily"),
        format!("lake/canonical/options_chain/{}", month())
    );
    assert_eq!(
        options_chain_partition(MarketId::Kr, "K200", "kis_option_board", "2026-10-16")
            .expect("board"),
        "lake/canonical/options_chain/market=KR/underlying=K200/source=kis_option_board/period=2026-10-16"
    );
    assert!(options_chain_partition(MarketId::Kr, "KQ150", "krx_open_api", "2026-10-16").is_err());
    assert!(options_chain_partition(MarketId::Kr, "K200", "guess", "2026-10-16").is_err());
}

#[test]
fn a_session_survives_a_commit_and_the_reader_takes_the_newest_knowable_revision() {
    let root = TempRoot::new("options-chain");
    let part = month();
    assert_eq!(generation(root.path(), &part).expect("probe"), None);
    assert!(
        read_observations(root.path(), &part, i64::MAX)
            .expect("read")
            .is_empty()
    );

    let restated = RECEIPT + 86_400_000_000_000;
    let batch = batch_of(&[
        Spec {
            right: "CALL",
            strike: 747_500,
            close: Some(1_235),
            revision: 0,
            ingested: RECEIPT,
        },
        Spec {
            right: "CALL",
            strike: 747_500,
            close: Some(1_240),
            revision: 1,
            ingested: restated,
        },
        Spec {
            right: "PUT",
            strike: 747_500,
            close: None,
            revision: 0,
            ingested: RECEIPT,
        },
    ]);
    commit(root.path(), batch, &part).expect("commit");
    assert_eq!(generation(root.path(), &part).expect("probe"), Some(1));

    let grace = OPTIONS_CHAIN_ADMISSION_DELAY_NS;
    assert!(
        read_observations(root.path(), &part, RECEIPT + grace - 60_000_000_000)
            .expect("read")
            .is_empty()
    );
    let morning = read_observations(root.path(), &part, RECEIPT + grace).expect("read");
    assert_eq!(
        morning
            .iter()
            .map(|o| (o.instrument_id.as_str(), o.revision, o.close))
            .collect::<Vec<_>>(),
        vec![
            ("K200-202611-C-747.5", 0, Some(12.35)),
            ("K200-202611-P-747.5", 0, None)
        ]
    );
    let call = &morning[0];
    assert_eq!(
        (call.iv, call.underlying_price, call.volume),
        (Some(21.5), Some(745.21), Some(1_520))
    );
    assert_eq!(call.blank_code("bid_raw"), Some("NOT_IN_SOURCE"));
    assert_eq!(call.blank_code("close_raw"), None);
    assert!((call.strike() - 747.5).abs() < 1e-9);
    let put = &morning[1];
    assert_eq!(put.blank_code("close_raw"), Some("SOURCE_BLANK"));
    assert_eq!(put.blank_code("iv_raw"), Some("SOURCE_ZERO"));
    // After the restatement's grace: the call's revision 1.
    let later = read_observations(root.path(), &part, restated + grace).expect("read");
    assert_eq!((later[0].revision, later[0].close), (1, Some(12.4)));
}

/// Replaces one column of `batch`.
fn with_column(batch: &RecordBatch, name: &str, column: ArrayRef) -> RecordBatch {
    let index = batch.schema().index_of(name).expect("column");
    let mut columns: Vec<ArrayRef> = batch.columns().to_vec();
    columns[index] = column;
    RecordBatch::try_new(batch.schema(), columns).expect("batch")
}

#[test]
fn a_row_in_another_partition_or_a_blank_without_its_reason_is_refused() {
    let good = || {
        batch_of(&[Spec {
            right: "CALL",
            strike: 747_500,
            close: Some(1_235),
            revision: 0,
            ingested: RECEIPT,
        }])
    };
    let root = TempRoot::new("options-chain-partition");
    let other_month = options_chain_partition_segment("KR", "K200", "krx_open_api", "2026-09");
    let board = options_chain_partition_segment("KR", "K200", "kis_option_board", "2026-10-16");
    assert!(commit(root.path(), good(), &other_month).is_err());
    assert!(commit(root.path(), good(), &board).is_err());
    assert!(commit(root.path(), good(), "market=KR/period=2026-10").is_err());
    // the close blank, its reason left out
    let unreasoned = with_column(
        &with_column(
            &good(),
            "close_raw",
            Arc::new(arrow::array::Int64Array::from(vec![None::<i64>])),
        ),
        "null_reasons",
        Arc::new(StringArray::from(vec![KRX_REASONS])),
    );
    assert!(commit(root.path(), unreasoned, &month()).is_err());
    assert!(commit(root.path(), good(), &month()).is_ok());
}
