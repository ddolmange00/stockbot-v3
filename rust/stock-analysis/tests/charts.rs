//! `chart_series.v1` · `chart_latest.v1` — the bar-set store and the conversion of the old files.

use std::path::PathBuf;

use serde_json::json;
use stock_analysis::charts;

const SECOND: i64 = 1_000_000_000;

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!(
            "stock-analysis-charts-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn set(id: &str, symbol: &str, interval: &str, bars: usize) -> String {
    let bars: Vec<_> = (0..bars)
        .map(|i| json!({"date": format!("2026-09-{:02}", i + 1), "close": 100.0 + i as f64}))
        .collect();
    serde_json::to_string_pretty(&json!({
        "schema_version": "chart_series.v1", "bar_set_id": id, "symbol": symbol,
        "market": "KR", "interval": interval, "as_of": "2026-09-27T19:07:02+00:00",
        "source": "kis_daily_history", "bars": bars,
    }))
    .unwrap()
}

const A: &str = "bars_cb1b55137087e6f66b2e8581";
const B: &str = "bars_00009713a264534f894ba133";

#[test]
fn sets_are_appended_by_id_and_pointers_move() {
    let t = Temp::new("put");
    let lake = t.0.join("lake");
    assert!(charts::series_partition("bars_zz").is_err());
    let a = charts::series_row(
        set(A, "000040", "1d", 3),
        "producer:t".into(),
        None,
        None,
        SECOND,
    )
    .unwrap();
    assert_eq!(a.bar_count, 3);
    let out = charts::put_series(&lake, vec![a.clone(), a.clone()], SECOND).unwrap();
    assert_eq!(out.iter().map(|o| o.added).sum::<usize>(), 1);
    charts::put_latest(&lake, vec![charts::latest_of(&a, SECOND)], SECOND).unwrap();
    let b = charts::series_row(
        set(B, "000040", "1d", 5),
        "producer:t".into(),
        None,
        None,
        SECOND,
    )
    .unwrap();
    charts::put_series(&lake, vec![b.clone()], 2 * SECOND).unwrap();
    let moved =
        charts::put_latest(&lake, vec![charts::latest_of(&b, 2 * SECOND)], 2 * SECOND).unwrap();
    assert_eq!(moved.replaced, 1);
    let pointers = charts::latest(&lake).unwrap();
    assert_eq!(pointers.len(), 1);
    assert_eq!(
        (pointers[0].bar_set_id.as_str(), pointers[0].bar_count),
        (B, 5)
    );
    let got = charts::get_series(
        &lake,
        &[
            A.to_string(),
            B.to_string(),
            "bars_000000000000000000000000".into(),
        ],
    )
    .unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(
        got[A].document,
        set(A, "000040", "1d", 3),
        "document verbatim"
    );
    assert!(charts::series_row("{}".into(), "x".into(), None, None, 1).is_err());
}

#[test]
fn old_revision_and_latest_files_convert_and_verify() {
    let t = Temp::new("convert");
    let data = t.0.join("data");
    let folder = data.join(charts::LEGACY_CHART_DIR);
    std::fs::create_dir_all(folder.join("by_id")).unwrap();
    std::fs::write(
        folder.join("by_id").join(format!("{A}.json")),
        set(A, "000040", "1d", 3),
    )
    .unwrap();
    // The latest file names a set that is not among the revisions: stored as a set too.
    std::fs::write(folder.join("KR_000040_1d.json"), set(B, "000040", "1d", 5)).unwrap();
    // Refused: the name is another id.
    std::fs::write(
        folder
            .join("by_id")
            .join("bars_111111111111111111111111.json"),
        set(A, "000040", "1d", 3),
    )
    .unwrap();
    let lake = t.0.join("lake");
    let before = charts::verify(&data, &lake).unwrap();
    assert_eq!(before.refused.len(), 3, "{:?}", before.refused);

    let report = charts::convert(&data, &lake).unwrap();
    assert_eq!(
        (
            report.revision_files,
            report.latest_files,
            report.added,
            report.pointers,
            report.refused.len()
        ),
        (2, 1, 2, 1, 1),
        "{:?}",
        report.refused
    );
    let again = charts::convert(&data, &lake).unwrap();
    assert_eq!(again.added, 0);
    let after = charts::verify(&data, &lake).unwrap();
    let names: Vec<&str> = after.refused.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["bars_111111111111111111111111.json"]);
    assert_eq!(charts::latest(&lake).unwrap()[0].bar_set_id, B);
}
