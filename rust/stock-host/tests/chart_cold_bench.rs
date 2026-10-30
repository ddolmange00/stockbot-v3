//! A cold and a warm first page of a KR minute chart over a copy of real lake partitions —
//! `STOCK_CHART_BENCH_ROOT` names a directory holding
//! `data/lake/canonical/bars/market=KR/tf=M1/date=…` (the current generation of each day, its
//! manifest and `CURRENT`); skipped without it, `--ignored`. The numbers of the one-instrument
//! minute read (2026-10-27: a cold KR `M5` first page decoded every row of ~12 day partitions,
//! ~550 k rows each, to keep one name's ~390 a day — 9–16.5 s on the desk).
//!
//! Each symbol is asked first for one timeframe (cold: nothing of it held) and then again (warm).
//! `M5` is derived from the `M1` partitions (no `M5` writer), so the second symbol's cold read is
//! taken on `M1` and a third symbol's on `M5` again.

use std::path::PathBuf;
use std::time::Instant;

use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{BARS_EXT_DATASET, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_host::surface_http::analysis::{self, chart};
use stock_lake::schema::{BARS_REST_DATASET, BARS_REST_EXT_DATASET};
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

/// A synthetic KR minute lake shaped as the desk's (2026-10-30): three trading days, each a
/// `bars` day of 2,000 instruments × 200 minutes sorted by instrument, a `bars_ext` day, and the
/// REST tape's `bars_rest` / `bars_rest_ext` days in 16 hash buckets — then a cold and a warm
/// `M1` first page with the extended sessions for three instruments one after another (the second
/// and third cold in generations the first read). Written under the temp directory, removed after.
#[test]
#[ignore = "writes a ~1.7 M-row synthetic minute lake and times cold first pages"]
fn synthetic_minute_lake_cold_and_warm_first_page_with_extended_sessions() {
    const SYMBOLS: usize = 2_000;
    const BUCKETS: u16 = 16;
    let root = std::env::temp_dir().join(format!("chart-synth-bench-{}", std::process::id()));
    let lake = chart::lake_root(&root);
    std::fs::create_dir_all(&lake).unwrap();
    let symbols: Vec<String> = (0..SYMBOLS)
        .map(|n| format!("{:06}", 100 + n * 7))
        .collect();
    let started = Instant::now();
    for day in ["2026-10-27", "2026-10-28", "2026-10-29"] {
        // 09:00 KST of `day`.
        let open_s = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp();
        let minute = |symbol: &str, minute_of_day: i64, source: &str| {
            let ts = (open_s + minute_of_day * 60) * 1_000_000_000;
            BarRow {
                instrument_id: symbol.to_string(),
                market: "KR".to_string(),
                ts_ns: ts,
                open: 70_000,
                high: 70_100,
                low: 69_900,
                close: 70_000 + minute_of_day % 50,
                price_scale: 0,
                volume: 100 + minute_of_day,
                turnover: Some(7_000_000),
                pit_available_at_ns: ts + 61_000_000_000,
                quality: "HEALTHY".to_string(),
                source_id: source.to_string(),
                revision: 0,
                ingested_at_ns: Some(ts + 62_000_000_000),
            }
        };
        let partition = format!("market=KR/tf=M1/date={day}");
        // Minutes of the day (UTC 00:00 = 09:00 KST): regular 09:00–12:19, pre 08:00–08:39,
        // the tape's regular 12:20–12:39 and after-hours 16:00–16:19.
        let rows = |range: std::ops::Range<i64>, source: &str| -> Vec<BarRow> {
            let minute = &minute;
            symbols
                .iter()
                .flat_map(|symbol| range.clone().map(move |m| minute(symbol, m, source)))
                .collect()
        };
        LakeWriter::new(&lake, "bench")
            .commit(&CommitUnit {
                partition: partition.clone(),
                rows: rows(0..200, "kis_domestic_minute_history"),
                source_revisions: Vec::new(),
            })
            .unwrap();
        LakeWriter::for_dataset(&lake, "bench", BARS_EXT_DATASET, Timeframe::M1)
            .commit(&CommitUnit {
                partition: partition.clone(),
                rows: rows(-60..-20, "kis_domestic_minute_history"),
                source_revisions: Vec::new(),
            })
            .unwrap();
        for (dataset, range) in [
            (BARS_REST_DATASET, 200..220),
            (BARS_REST_EXT_DATASET, 420..440),
        ] {
            let mut buckets: std::collections::BTreeMap<String, Vec<BarRow>> =
                std::collections::BTreeMap::new();
            for symbol in &symbols {
                let bucket =
                    bars_partition_bucketed(MarketId::Kr, Timeframe::M1, day, symbol, BUCKETS)
                        .unwrap();
                let bucket = format!(
                    "{partition}/{}",
                    bucket.rsplit('/').next().unwrap_or_default()
                );
                buckets
                    .entry(bucket)
                    .or_default()
                    .extend(range.clone().map(|m| minute(symbol, m, "kis-rest")));
            }
            for (bucket, rows) in buckets {
                LakeWriter::for_dataset(&lake, "bench", dataset, Timeframe::M1)
                    .commit(&CommitUnit {
                        partition: bucket,
                        rows,
                        source_revisions: Vec::new(),
                    })
                    .unwrap();
            }
        }
    }
    eprintln!("BENCH synthetic lake written in {:?}", started.elapsed());
    let reads = analysis::InstrumentReads::new(&root);
    for symbol in [&symbols[10], &symbols[1_000], &symbols[1_999]] {
        let inst = analysis::instrument(Some("KR"), Some(symbol)).unwrap();
        let started = Instant::now();
        let (cold, _) =
            chart::read_tf(&reads, &inst, chart::Tf::M1, chart::DEFAULT_BARS, true).unwrap();
        let cold_took = started.elapsed();
        let started = Instant::now();
        let (warm, _) =
            chart::read_tf(&reads, &inst, chart::Tf::M1, chart::DEFAULT_BARS, true).unwrap();
        let warm_took = started.elapsed();
        let rows = |data: &serde_json::Value| data["rows"].as_array().map_or(0, Vec::len);
        assert_eq!(rows(&cold), rows(&warm), "{symbol}");
        assert_eq!(cold["rows"], warm["rows"], "{symbol}");
        eprintln!(
            "BENCH synthetic {symbol} M1 ext: cold {cold_took:?} · warm {warm_took:?} · {} bars · \
             extended {} · rest {}",
            rows(&cold),
            cold["extended"],
            cold["rest_rows"]
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
#[ignore = "reads a copy of real KR minute partitions (STOCK_CHART_BENCH_ROOT)"]
fn kr_minute_chart_cold_and_warm_first_page() {
    let Some(root) = std::env::var_os("STOCK_CHART_BENCH_ROOT").map(PathBuf::from) else {
        eprintln!("STOCK_CHART_BENCH_ROOT not set — skipped");
        return;
    };
    let reads = analysis::InstrumentReads::new(&root);
    for (symbol, tf) in [
        ("005930", chart::Tf::M5),
        ("000660", chart::Tf::M1),
        ("035420", chart::Tf::M5),
    ] {
        let inst = analysis::instrument(Some("KR"), Some(symbol)).unwrap();
        let started = Instant::now();
        let (cold, _) = chart::read_tf(&reads, &inst, tf, chart::DEFAULT_BARS, false).unwrap();
        let cold_took = started.elapsed();
        let started = Instant::now();
        let (warm, _) = chart::read_tf(&reads, &inst, tf, chart::DEFAULT_BARS, false).unwrap();
        let warm_took = started.elapsed();
        let rows = |data: &serde_json::Value| data["rows"].as_array().map_or(0, Vec::len);
        assert_eq!(rows(&cold), rows(&warm), "{symbol} {}", tf.code());
        eprintln!(
            "BENCH {symbol} {}: cold {cold_took:?} · warm {warm_took:?} · {} bars",
            tf.code(),
            rows(&cold)
        );
    }
    eprintln!(
        "BENCH cache: {} partitions, {} rows",
        reads.intraday().partitions(),
        reads.intraday().rows()
    );
}
