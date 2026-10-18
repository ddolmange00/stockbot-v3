//! Parity of `stock_analysis::us_core_screen` + `us_core_screen_forward` with the legacy Python US
//! core screen on `fixtures/us_core_screen_parity.json` — a frozen golden: inputs plus the outputs
//! the Python originals produced on them (revision d8b037042, the last with the Python; the screen,
//! its forward ledger and their one-shot generator were deleted with this port). Nothing here
//! calls or re-implements the Python: the test seeds the fixture's inputs and compares the Rust
//! outputs with the stored ones.
//!
//! What the golden holds: `world` (the session axis with each session's regular-open `ts_ns`, per
//! symbol the D1 opens / closes in cents and volumes aligned to the axis, `null` = no bar, high =
//! max(open, close) + close/100 and low = min(open, close) − close/50 in integer cents; the
//! per-month `source_revisions` lineage with one session left uncovered and one holding a tenth of
//! the market; the universe master, the NASDAQ screener cache, the SEC compact facts files as raw
//! text and the facts receipt), `runs` (three `run_us_core_screen.py` runs at fixed instants: CLI
//! flags, the `core_screen.v1` text handed to the lake, the forward ledger before and after with the
//! scratch analysis root written `<ANALYSIS_ROOT>`; the third run's ledger carries hand-made
//! registrations — a screen never stored, an entry date off the calendar, twelve measured months of
//! one cohort) and `kernels` (CPython values on chosen inputs).
//!
//! * kernels: CPython's `round`, `repr`, `format(.1f)`, built-in `sum`, `statistics.median` /
//!   `fmean` / `stdev`, `isoformat`, the legacy `spearman_ic` and `percentile_ranks` — bit for bit;
//! * end to end: the same synthetic world (the D1 lake with its coverage lineage, universe master,
//!   NASDAQ screener cache, SEC compact facts with a corrupt and two refused files, the facts
//!   receipt) screened at three instants. Each run's `core_screen.v1` text must equal the text the
//!   Python handed the lake, byte for byte, and the forward ledger after it must equal the Python's
//!   file (the ledger before each run is the Python's, the third carrying hand-made registrations).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use serde_json::Value;
use stock_analysis::core_screen;
use stock_analysis::py_compat::{
    Dumps, PyValue, fmean, isoformat_utc, median, py_fixed, py_round, py_sum, stdev,
};
use stock_analysis::us_core_screen::{ScreenOptions, ScreenPaths, percentile_ranks, run};
use stock_analysis::us_core_screen_forward::spearman_ic;
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_lake::commit::{CommitRequest, commit_partition};

fn golden() -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/us_core_screen_parity.json"
    ))
    .expect("fixture");
    serde_json::from_str(&text).expect("json")
}

fn f(v: &Value) -> f64 {
    v.as_f64().expect("number")
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array().expect("list").iter().map(f).collect()
}

fn same(a: Option<f64>, b: Option<f64>, what: &str) {
    match (a, b) {
        (None, None) => {}
        (Some(x), Some(y)) => assert!(
            x.to_bits() == y.to_bits(),
            "{what}: rust {x:?} != python {y:?}"
        ),
        _ => panic!("{what}: rust {a:?} != python {b:?}"),
    }
}

#[test]
fn round_repr_and_fixed_are_cpythons() {
    let g = golden();
    let k = &g["kernels"];
    for case in k["round"].as_array().unwrap() {
        let (x, n) = (f(&case["x"]), case["n"].as_u64().unwrap() as usize);
        same(
            Some(py_round(x, n)),
            Some(f(&case["out"])),
            &format!("round({x:?}, {n})"),
        );
    }
    for case in k["repr"].as_array().unwrap() {
        let x = f(&case["x"]);
        assert_eq!(
            Dumps::DEFAULT.text(&PyValue::Float(x)),
            case["out"].as_str().unwrap(),
            "repr({x:?})"
        );
    }
    for case in k["fixed1"].as_array().unwrap() {
        let x = f(&case["x"]);
        assert_eq!(
            py_fixed(x, 1),
            case["out"].as_str().unwrap(),
            "format({x:?}, '.1f')"
        );
    }
}

#[test]
fn sum_median_fmean_stdev_are_cpythons() {
    let g = golden();
    let k = &g["kernels"];
    for case in k["sum"].as_array().unwrap() {
        let xs = floats(&case["xs"]);
        same(
            Some(py_sum(&xs)),
            Some(f(&case["out"])),
            &format!("sum({xs:?})"),
        );
    }
    for case in k["median"].as_array().unwrap() {
        let xs = floats(&case["xs"]);
        same(
            median(&xs),
            Some(f(&case["out"])),
            &format!("median({xs:?})"),
        );
    }
    for case in k["fmean"].as_array().unwrap() {
        let xs = floats(&case["xs"]);
        same(fmean(&xs), Some(f(&case["out"])), &format!("fmean({xs:?})"));
    }
    for case in k["stdev"].as_array().unwrap() {
        let xs = floats(&case["xs"]);
        same(stdev(&xs), Some(f(&case["out"])), &format!("stdev({xs:?})"));
    }
    for case in k["isoformat"].as_array().unwrap() {
        assert_eq!(
            isoformat_utc(case["ns"].as_i64().unwrap()),
            case["out"].as_str().unwrap()
        );
    }
}

#[test]
fn spearman_and_percentile_ranks_are_the_legacy_ones() {
    let g = golden();
    let k = &g["kernels"];
    for case in k["spearman"].as_array().unwrap() {
        let (x, y) = (floats(&case["x"]), floats(&case["y"]));
        same(
            spearman_ic(&x, &y),
            case["out"].as_f64(),
            &format!("spearman({x:?}, {y:?})"),
        );
    }
    for case in k["percentile_ranks"].as_array().unwrap() {
        let mut xs: Vec<Option<f64>> = case["xs"]
            .as_array()
            .unwrap()
            .iter()
            .map(Value::as_f64)
            .collect();
        for i in case["inf_at"].as_array().unwrap() {
            xs[i.as_u64().unwrap() as usize] = Some(f64::INFINITY);
        }
        let want: Vec<Option<f64>> = case["out"]
            .as_array()
            .unwrap()
            .iter()
            .map(Value::as_f64)
            .collect();
        let got = percentile_ranks(&xs);
        assert_eq!(got.len(), want.len());
        for (i, (a, b)) in got.iter().zip(&want).enumerate() {
            same(*a, *b, &format!("percentile_ranks({xs:?})[{i}]"));
        }
    }
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-uscs-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The world's D1 bars, one commit per month partition with the lineage the Python seeding wrote
/// (prices at scale 2 — the Python wrote each row at its shortest scale; the values read are equal).
fn seed_lake(world: &Value, canonical: &Path) {
    let sessions: Vec<&str> = world["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let ts: Vec<i64> = world["session_ts_ns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    let pit = world["pit_ns"].as_i64().unwrap();
    let source = world["source_id"].as_str().unwrap();
    let bars = world["bars"].as_object().unwrap();
    for (partition, lineage) in world["lineage"].as_object().unwrap() {
        let period = partition.rsplit("period=").next().unwrap().replace('-', "");
        let mut rows: Vec<(String, i64, i64, i64, i64, i64, i64)> = Vec::new();
        for (i, day) in sessions.iter().enumerate() {
            if !day.starts_with(&period) {
                continue;
            }
            for (symbol, series) in bars {
                let (Some(o), Some(c), Some(v)) = (
                    series["open"][i].as_i64(),
                    series["close"][i].as_i64(),
                    series["volume"][i].as_i64(),
                ) else {
                    continue;
                };
                let (high, low) = (o.max(c) + c / 100, o.min(c) - c / 50);
                rows.push((symbol.clone(), ts[i], o, high, low, c, v));
            }
        }
        let n = rows.len();
        type Row = (String, i64, i64, i64, i64, i64, i64);
        let col = |pick: fn(&Row) -> i64| -> ArrayRef {
            Arc::new(Int64Array::from_iter_values(rows.iter().map(pick)))
        };
        let columns: Vec<ArrayRef> = vec![
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.0.clone()),
            )),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n("US", n))),
            col(|r| r.1),
            col(|r| r.2),
            col(|r| r.3),
            col(|r| r.4),
            col(|r| r.5),
            Arc::new(UInt8Array::from_iter_values(std::iter::repeat_n(2u8, n))),
            col(|r| r.6),
            Arc::new(Int64Array::from_iter(std::iter::repeat_n(None::<i64>, n))),
            Arc::new(Int64Array::from_iter_values(std::iter::repeat_n(pit, n))),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                "HEALTHY", n,
            ))),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                source, n,
            ))),
            Arc::new(UInt32Array::from_iter_values(std::iter::repeat_n(0u32, n))),
        ];
        let batch = RecordBatch::try_new(Arc::new(bars_schema(Timeframe::D1)), columns)
            .expect("bars batch");
        let revisions: Vec<String> = lineage
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        commit_partition(&CommitRequest {
            root: canonical,
            dataset: "bars",
            partition,
            batches: &[batch],
            schema_version: "bars.v1",
            key_columns: &["instrument_id", "ts_ns", "revision"],
            expected_prev: 0,
            writer_id: "test",
            source_revisions: &revisions,
            heartbeat_rows: None,
        })
        .expect("commit bars");
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text.as_bytes()).unwrap();
}

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[test]
fn three_runs_write_the_pythons_documents_and_ledgers() {
    let g = golden();
    let world = &g["world"];
    let temp = Temp::new();
    let data = temp.0.join("data");
    let paths = ScreenPaths::under(&data);
    seed_lake(world, &paths.canonical_lake);
    write(
        &paths.state_dir.join("us_universe_master.json"),
        &serde_json::to_string(&world["universe_master"]).unwrap(),
    );
    write(
        &paths
            .observe_dir
            .join("universe")
            .join("nasdaq_screener.json"),
        &serde_json::to_string(&world["screener"]).unwrap(),
    );
    for (symbol, text) in world["facts_files"].as_object().unwrap() {
        write(
            &paths
                .observe_dir
                .join("sec_facts")
                .join(format!("{symbol}.json")),
            text.as_str().unwrap(),
        );
    }
    write(
        &paths.observe_dir.join("sec_facts").join("_receipt.json"),
        &serde_json::to_string(&world["receipt"]).unwrap(),
    );
    let root_text = {
        let text = paths.analysis_lake.display().to_string();
        let text = if cfg!(windows) {
            text.replace('/', "\\")
        } else {
            text
        };
        let quoted = serde_json::to_string(&text).unwrap();
        quoted[1..quoted.len() - 1].to_string()
    };
    let ledger = paths.learning_dir.join("us_core_screen_forward.json");

    for (index, case) in g["runs"].as_array().unwrap().iter().enumerate() {
        match case["ledger_before"].as_str() {
            Some(text) => write(&ledger, &text.replace("<ANALYSIS_ROOT>", &root_text)),
            None => assert!(!ledger.exists(), "run {index}: no ledger yet"),
        }
        let args: Vec<&str> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let option = |flag: &str| {
            args.iter()
                .position(|a| *a == flag)
                .map(|at| args[at + 1].parse::<usize>().unwrap())
        };
        let options = ScreenOptions {
            top_n: option("--top-n").unwrap_or(50),
            print_top: option("--print-top").unwrap_or(20),
            skip_forward: false,
        };
        let mut lines: Vec<String> = Vec::new();
        let mut sink = |line: &str| lines.push(line.to_string());
        let result = run(
            &paths,
            &options,
            case["now_ns"].as_i64().unwrap(),
            &mut sink,
        );
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(e) => panic!("run {index}: {} — {lines:#?}", e.message()),
        };
        assert_eq!(case["exit"].as_i64(), Some(0));

        let want = case["document"].as_str().unwrap();
        if outcome.document != want {
            let got: Value = serde_json::from_str(&outcome.document).unwrap();
            let expected: Value = serde_json::from_str(want).unwrap();
            assert_eq!(got, expected, "run {index}: document values");
            panic!("run {index}: same values, different text");
        }
        // The lake hands back the same document (`core_screen::get`, what every reader reads).
        let trading_date = serde_json::from_str::<Value>(want).unwrap()["trading_date"]
            .as_str()
            .unwrap()
            .to_string();
        let stored = core_screen::get(&paths.analysis_lake, "US", &trading_date)
            .unwrap()
            .unwrap();
        assert_eq!(
            stored,
            serde_json::from_str::<Value>(want).unwrap(),
            "run {index}: stored"
        );

        let written = String::from_utf8(std::fs::read(&ledger).unwrap()).unwrap();
        if cfg!(windows) {
            assert!(written.contains("\r\n"), "run {index}: text-mode line ends");
        }
        let got = lf(&written.replace(&root_text, "<ANALYSIS_ROOT>"));
        let want = lf(case["ledger_after"].as_str().unwrap());
        if got != want {
            let a: Value = serde_json::from_str(&got).unwrap();
            let b: Value = serde_json::from_str(&want).unwrap();
            assert_eq!(a, b, "run {index}: ledger values");
            panic!("run {index}: ledger values equal, bytes differ");
        }
    }
}

/// T4.12: the sector and cap cache of the US reference source (the screener's, or after the
/// switch the SEC-sourced one) written before the screen's session, or without a date, is refused
/// with its cause — never read as the session's sectors and caps.
#[test]
fn a_sector_cache_older_than_the_session_is_refused_with_its_cause() {
    let g = golden();
    let world = &g["world"];
    let case = &g["runs"].as_array().unwrap()[0];
    for (fetched, cause) in [
        (Value::from("20260601"), "US_SECTOR_CACHE_STALE"),
        (Value::Null, "US_SECTOR_CACHE_UNDATED"),
    ] {
        let temp = Temp::new();
        let paths = ScreenPaths::under(&temp.0.join("data"));
        seed_lake(world, &paths.canonical_lake);
        write(
            &paths.state_dir.join("us_universe_master.json"),
            &serde_json::to_string(&world["universe_master"]).unwrap(),
        );
        let mut cache = world["screener"].clone();
        cache["fetched_date"] = fetched;
        write(
            &paths
                .observe_dir
                .join("universe")
                .join(stock_analysis::compute::us_reference_cache()),
            &serde_json::to_string(&cache).unwrap(),
        );
        let mut lines: Vec<String> = Vec::new();
        let mut sink = |line: &str| lines.push(line.to_string());
        let options = ScreenOptions {
            top_n: 10,
            print_top: 0,
            skip_forward: true,
        };
        let refused = match run(
            &paths,
            &options,
            case["now_ns"].as_i64().unwrap(),
            &mut sink,
        ) {
            Ok(_) => panic!("a {cause} cache was read"),
            Err(refused) => refused,
        };
        assert!(refused.message().contains(cause), "{}", refused.message());
    }
}
