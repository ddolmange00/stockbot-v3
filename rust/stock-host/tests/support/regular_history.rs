//! Fixture: the canonical lake's minute history the regular-session book reads
//! (`composition::regular_sessions`): per session, one continuous-session
//! minute of each instrument carrying its whole regular volume and turnover —
//! the book sums what the accumulation would — committed after the close, as
//! the minute ingest writes a day.
#![allow(dead_code)]

use std::fs;
use std::path::Path;

use chrono::{Datelike, NaiveDate, TimeZone};
use stock_data::calendar::market_tz;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_lake::{GenerationManifest, ManifestDraft};
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommitUnit, LakeWriter};

/// One instrument's session: `(instrument, price at the market's price scale,
/// regular volume)`; its turnover is price × volume.
pub type Day = (String, i64, i64);

fn local(market: MarketId, day: NaiveDate, hour: u32, minute: u32) -> i64 {
    market_tz(market)
        .with_ymd_and_hms(day.year(), day.month(), day.day(), hour, minute, 0)
        .single()
        .expect("a local instant")
        .timestamp_nanos_opt()
        .expect("nanos")
}

/// Commits `market`'s minute partition of each session of `sessions` under
/// the canonical lake `canonical`: each instrument's one minute at 10:00
/// local, received and committed at 18:00 local that day.
pub fn commit_sessions(canonical: &Path, market: MarketId, sessions: &[(NaiveDate, Vec<Day>)]) {
    let scale = market.price_scale();
    for (day, rows) in sessions {
        let start = local(market, *day, 10, 0);
        let received = local(market, *day, 18, 0);
        let rows: Vec<BarRow> = rows
            .iter()
            .map(|(instrument, price, volume)| BarRow {
                instrument_id: instrument.clone(),
                market: market.code().to_string(),
                ts_ns: start,
                open: *price,
                high: *price,
                low: *price,
                close: *price,
                price_scale: scale,
                volume: *volume,
                turnover: Some(price * volume),
                pit_available_at_ns: received,
                quality: "HEALTHY".to_string(),
                source_id: "regular-history-fixture".to_string(),
                revision: 0,
                ingested_at_ns: Some(received),
            })
            .collect();
        let partition = format!("market={}/tf=M1/date={day}", market.code());
        let mut writer = LakeWriter::for_dataset(
            canonical.to_path_buf(),
            "regular-history-fixture",
            BARS_DATASET,
            Timeframe::M1,
        );
        let manifest = writer
            .commit(&CommitUnit {
                partition: partition.clone(),
                rows,
                source_revisions: Vec::new(),
            })
            .expect("a minute generation");
        // The generation dated the evening of its day, as the ingest commits it.
        let sealed = GenerationManifest::seal(ManifestDraft {
            dataset: manifest.dataset().to_string(),
            partition: manifest.partition().to_string(),
            generation: manifest.generation(),
            schema_version: manifest.schema_version().to_string(),
            files: manifest.files().to_vec(),
            committed_at_ns: received,
            source_revisions: manifest.source_revisions().to_vec(),
            writer_id: manifest.writer_id().to_string(),
        })
        .expect("sealed");
        let dir = layout::partition_dir(canonical, BARS_DATASET, &partition).expect("partition");
        fs::write(
            layout::manifest_path(&dir, manifest.generation()),
            sealed.to_json_bytes().expect("manifest bytes"),
        )
        .expect("manifest dated");
    }
}

/// The KR cohort a regular-session X-1 floor reads: `size` cap-eligible
/// instruments `KRX:9xxxxx` trading `volume × (j + 1)` at 10,000 won each —
/// regular turnover `(j + 1) × volume × 10,000` won.
pub fn kr_cohort(size: i64, volume: i64) -> Vec<Day> {
    (0..size)
        .map(|j| (format!("KRX:9{j:05}"), 10_000, volume * (j + 1)))
        .collect()
}
