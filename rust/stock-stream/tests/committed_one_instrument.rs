//! `read_committed_bars_in_one` (2026-10-27): one instrument's rows of a committed minute
//! partition are exactly the rows the whole read gives of it — the same generation, provenance
//! and quarantine report — an instrument the partition does not hold reads as no rows, and a `D1`
//! partition is refused (its session rule reads the month whole).

mod common;

use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::bars_partition;
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_stream::pipeline::{
    BARS_DATASET, BarRow, CommitUnit, LakeWriter, SOURCE_ID, read_committed_bars_in,
    read_committed_bars_in_one,
};

const SECOND: i64 = 1_000_000_000;
const DATE: &str = "2026-10-22";
/// 2026-10-22 09:00 KST.
const OPEN_S: i64 = 1_792_627_200;

fn bar(instrument: &str, minute: i64) -> BarRow {
    let ts = (OPEN_S + minute * 60) * SECOND;
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: ts,
        open: 70_000,
        high: 70_100 + minute,
        low: 69_900,
        close: 70_000 + minute * 10,
        price_scale: 0,
        volume: 10 + minute,
        turnover: Some(700_000),
        pit_available_at_ns: ts + 60 * SECOND,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        ingested_at_ns: Some(ts + 61 * SECOND),
    }
}

#[test]
fn one_instrument_reads_exactly_its_rows_of_the_whole_read() {
    let root = common::TempRoot::new("one-instrument");
    let domain = bars_partition(MarketId::Kr, Timeframe::M1, DATE).expect("partition");
    let partition = layout::from_domain_partition(BARS_DATASET, &domain).expect("lake partition");
    let mut rows = Vec::new();
    for instrument in ["000660", "005930", "035420"] {
        for minute in 0..30 {
            rows.push(bar(instrument, minute));
        }
    }
    let mut writer = LakeWriter::new(root.path(), "one-instrument");
    writer
        .commit(&CommitUnit {
            partition: partition.clone(),
            rows,
            source_revisions: vec![format!("kis-ws:H0STCNT0:{DATE}")],
        })
        .expect("commit");

    let whole = read_committed_bars_in(root.path(), BARS_DATASET, &partition, u64::MAX)
        .expect("read")
        .expect("committed");
    let one = read_committed_bars_in_one(root.path(), BARS_DATASET, &partition, u64::MAX, "005930")
        .expect("read")
        .expect("committed");
    let expected: Vec<&BarRow> = whole
        .rows
        .iter()
        .filter(|row| row.instrument_id == "005930")
        .collect();
    assert_eq!(expected.len(), 30);
    assert_eq!(one.rows.iter().collect::<Vec<_>>(), expected);
    assert_eq!(one.generation, whole.generation);
    assert_eq!(one.committed_at_ns, whole.committed_at_ns);
    assert_eq!(one.schema_version, whole.schema_version);
    assert_eq!(one.source_revisions, whole.source_revisions);
    assert_eq!(one.quarantined, whole.quarantined);

    // Held nowhere in the partition: the committed generation, no rows.
    let none =
        read_committed_bars_in_one(root.path(), BARS_DATASET, &partition, u64::MAX, "999999")
            .expect("read")
            .expect("committed");
    assert!(none.rows.is_empty());

    // The whole-generation bound holds here too: refused from the manifest, before a file is read.
    assert!(
        read_committed_bars_in_one(root.path(), BARS_DATASET, &partition, 10, "005930").is_err()
    );
}

#[test]
fn a_daily_partition_is_refused() {
    let root = common::TempRoot::new("one-instrument-d1");
    let domain = bars_partition(MarketId::Kr, Timeframe::D1, DATE).expect("partition");
    let partition = layout::from_domain_partition(BARS_DATASET, &domain).expect("lake partition");
    let refused =
        read_committed_bars_in_one(root.path(), BARS_DATASET, &partition, u64::MAX, "005930");
    assert!(refused.is_err(), "a D1 partition is read whole");
}
