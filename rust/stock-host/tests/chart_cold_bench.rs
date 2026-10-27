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

use stock_host::surface_http::analysis::{self, chart};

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
