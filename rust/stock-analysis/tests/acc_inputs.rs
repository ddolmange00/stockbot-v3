//! `acc_inputs_rows.v1`: an `acc_inputs.v1` snapshot put into the analysis lake reads back as the
//! same document (defaults, an instrument listed with no input, every input object verbatim), is
//! listed under the JSON producer's file name, re-puts as no change and refuses a different
//! snapshot under the same identity.
use std::path::PathBuf;
use std::time::Instant;

use serde_json::{Value, json};
use stock_analysis::acc_inputs::{self, SnapshotKey};

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-analysis-acc-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn snapshot(produced: i64, flows: i64) -> Value {
    json!({
        "schema": "acc_inputs.v1", "market": "KR", "as_of_date": "2026-10-02",
        "as_of_ns": 1_790_922_600_000_000_000_i64, "produced_at_ns": produced,
        "producer": {"job": "stockbot_io.jobs.ingest_acc_inputs", "version": "1.0.0"},
        "sources": [{"source_id": "dart_list", "status": "OK", "detail": "정기 1",
                     "complete_from": "2026-06-24", "revision": "sha256:ab"}],
        "defaults": {"holdings": {"status": "UNSUPPORTED", "reason": "기관 보유율 원천 없음"}},
        "instruments": {
            "005930": {
                "flows": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": "2026-07-01",
                          "complete_through": "2026-10-02",
                          "records": [{"date": "2026-10-02", "foreign": flows, "institution": -5},
                                      {"date": "2026-10-01", "foreign": 3, "institution": 0}]},
                "financials": {"status": "MISSING", "reason": "정기보고서 없음"},
                "coverage": {"status": "PRESENT", "quality": "DEGRADED", "census": null,
                             "report_dates": ["2026-05-02"], "sources": ["kis_invest_opinion"]}
            },
            "000660": {}
        }
    })
}

#[test]
fn a_snapshot_reads_back_as_the_same_document_under_its_file_name() {
    let lake = Temp::new("roundtrip");
    let produced = 1_790_937_714_404_596_100_i64;
    let original = snapshot(produced, 10);
    let bytes = serde_json::to_vec_pretty(&original).unwrap();
    let report = acc_inputs::put(&lake.0, &bytes).expect("put");
    assert!(report.added);
    assert_eq!(report.generation, 1);
    assert_eq!(
        report.partition,
        "market=KR/snapshot=2026-10-02.1790937714404596100"
    );
    // SNAPSHOT + DEFAULTS/holdings + 3 inputs of 005930 + the empty 000660 entry.
    assert_eq!(report.rows, 6);

    let names = acc_inputs::snapshot_names(&lake.0, "KR").expect("names");
    assert_eq!(
        names,
        vec!["2026-10-02.1790937714404596100.acc_inputs.v1.json"]
    );
    assert!(
        acc_inputs::snapshot_names(&lake.0, "US")
            .expect("US")
            .is_empty()
    );
    let back: Value =
        serde_json::from_slice(&acc_inputs::snapshot_bytes(&lake.0, "KR", &names[0]).unwrap())
            .unwrap();
    assert_eq!(back, original);

    // Again, in another byte layout: no change.
    let again = acc_inputs::put(&lake.0, &serde_json::to_vec(&original).unwrap()).expect("again");
    assert!(!again.added);
    assert_eq!(again.generation, 1);
    // Another snapshot under the same identity is refused, and the committed one stays.
    let other = serde_json::to_vec(&snapshot(produced, 11)).unwrap();
    let refused = acc_inputs::put(&lake.0, &other).expect_err("a different snapshot");
    assert!(
        refused
            .to_string()
            .contains("already holds another snapshot"),
        "{refused}"
    );
    let kept: Value =
        serde_json::from_slice(&acc_inputs::snapshot_bytes(&lake.0, "KR", &names[0]).unwrap())
            .unwrap();
    assert_eq!(kept, original);
}

#[test]
fn snapshots_list_oldest_first_and_a_document_without_defaults_stays_without() {
    let lake = Temp::new("listing");
    let mut later = snapshot(1_790_937_714_404_596_100, 1);
    later.as_object_mut().unwrap().remove("defaults");
    let earlier = snapshot(1_790_930_000_000_000_000, 2);
    for document in [&later, &earlier] {
        acc_inputs::put(&lake.0, &serde_json::to_vec(document).unwrap()).expect("put");
    }
    let keys = acc_inputs::snapshots(&lake.0, "KR").expect("keys");
    assert_eq!(
        keys.iter().map(|k| k.produced_at_ns).collect::<Vec<_>>(),
        vec![1_790_930_000_000_000_000, 1_790_937_714_404_596_100]
    );
    let back: Value =
        serde_json::from_slice(&acc_inputs::document(&lake.0, &keys[1]).unwrap()).unwrap();
    assert_eq!(back, later);
    assert!(back.get("defaults").is_none());
    let name = keys[0].file_name();
    assert_eq!(SnapshotKey::from_file_name("KR", &name).unwrap(), keys[0]);
}

#[test]
fn a_document_that_is_not_a_snapshot_is_refused_before_anything_is_written() {
    let lake = Temp::new("refused");
    for (document, why) in [
        (json!({"schema": "acc_inputs.v2"}), "schema"),
        (
            {
                let mut d = snapshot(1_790_937_714_404_596_100, 1);
                d["market"] = json!("JP");
                d
            },
            "market",
        ),
        (
            {
                let mut d = snapshot(1_790_937_714_404_596_100, 1);
                d["produced_at_ns"] = json!(1);
                d
            },
            "produced_at_ns",
        ),
        (
            {
                let mut d = snapshot(1_790_937_714_404_596_100, 1);
                d["instruments"]["005930"]["flows"]["complete_from"] = json!("07/01");
                d
            },
            "complete_from",
        ),
    ] {
        let error =
            acc_inputs::put(&lake.0, &serde_json::to_vec(&document).unwrap()).expect_err(why);
        assert!(error.to_string().contains(why), "{why}: {error}");
    }
    assert!(
        acc_inputs::snapshot_names(&lake.0, "KR")
            .unwrap()
            .is_empty()
    );
}

/// Measurement on a real producer file (read only; written into a temp lake):
/// `STOCK_ACC_MEASURE=<…acc_inputs.v1.json> cargo test -p stock-analysis --test acc_inputs -- --ignored --nocapture`.
#[test]
#[ignore = "measurement on a real snapshot file named by STOCK_ACC_MEASURE"]
fn measure_a_real_snapshot() {
    let Some(path) = std::env::var_os("STOCK_ACC_MEASURE") else {
        return;
    };
    let bytes = std::fs::read(&path).expect("snapshot file");
    let lake = Temp::new("measure");
    let started = Instant::now();
    let report = acc_inputs::put(&lake.0, &bytes).expect("put");
    let put_ms = started.elapsed().as_millis();
    let mut parquet = 0u64;
    let mut stack = vec![lake.0.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
            } else {
                parquet += entry.metadata().unwrap().len();
            }
        }
    }
    let name = acc_inputs::snapshot_names(&lake.0, &report.partition[7..9]).unwrap();
    let started = Instant::now();
    let back = acc_inputs::snapshot_bytes(&lake.0, &report.partition[7..9], &name[0]).unwrap();
    let read_ms = started.elapsed().as_millis();
    let original: Value = serde_json::from_slice(&bytes).unwrap();
    let returned: Value = serde_json::from_slice(&back).unwrap();
    assert_eq!(original, returned);
    println!(
        "json {} bytes -> lake {} bytes on disk ({} rows); put {put_ms} ms, read+rebuild {read_ms} ms",
        bytes.len(),
        parquet,
        report.rows
    );
}
