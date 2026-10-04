//! `stock_data::bars_ingest::scan::{day_states, held_bars}` against `fixtures/day_states_parity.json` —
//! the verdicts `scripts/ops/ingest_daily.py` `day_states` and `scripts/ops/backfill_krx_board.py`
//! `held_bars` produced on the same committed partitions (`fixtures/gen_day_states_parity.py`).

use serde_json::Value;
use stock_data::bars_ingest::markers::bar_coverage_of;
use stock_data::bars_ingest::scan::{HeldRow, ScanRow, day_states, held_bars};
use stock_data::calendar::market_tz;
use stock_domain::market::MarketId;

/// 2024-01-02 (KRX opened 10:00): a session held under the migrated 09:00 label is present for a
/// run that would write it at 10:00 — the daily bar's identity is the session date, not the label.
#[test]
fn a_session_held_under_another_label_is_present() {
    const OPEN_0900: i64 = 1_704_153_600_000_000_000; // 2024-01-02 09:00 KST
    const OPEN_1000: i64 = 1_704_157_200_000_000_000; // 2024-01-02 10:00 KST
    let rows = [ScanRow {
        instrument_id: "000100",
        ts_ns: OPEN_0900,
        price_scale: 0,
        turnover: None,
        quality: "HEALTHY",
        source_id: "krx_daily_history",
        revision: 0,
    }];
    let coverage = bar_coverage_of::<String>(&[]).unwrap();
    let universe = vec!["000100".to_string(), "000200".to_string()];
    let states = day_states(
        &rows,
        &coverage,
        &[
            ("2024-01-02".to_string(), OPEN_1000),
            (
                "2024-01-03".to_string(),
                OPEN_1000 + 86_400_000_000_000 - 3_600_000_000_000,
            ),
        ],
        Some(&universe),
        None,
        market_tz(MarketId::Kr),
    );
    assert!(states[0].present, "the 09:00 row holds the session");
    assert_eq!(states[0].missing, vec!["000200".to_string()]);
    assert!(!states[1].present);
}

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/day_states_parity.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

fn scan_rows(rows: &[Value]) -> Vec<ScanRow<'_>> {
    rows.iter()
        .map(|r| ScanRow {
            instrument_id: r[0].as_str().unwrap(),
            ts_ns: r[2].as_i64().unwrap(),
            price_scale: r[7].as_i64().unwrap(),
            turnover: r[9].as_i64(),
            quality: r[11].as_str().unwrap(),
            source_id: r[12].as_str().unwrap(),
            revision: r[13].as_i64().unwrap(),
        })
        .collect()
}

#[test]
fn day_states_match_the_python_original() {
    let fx = fixture();
    let partitions = &fx["day_states"]["partitions"];
    for case in fx["day_states"]["cases"].as_array().unwrap() {
        let market = case["market"].as_str().unwrap();
        let partition = &partitions[market];
        let rows = scan_rows(partition["rows"].as_array().unwrap());
        let lineage: Vec<String> = partition["source_revisions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let coverage = bar_coverage_of(&lineage).unwrap();
        let expected: Option<Vec<String>> = case["expected"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect());
        let bench = case["benchmark"].as_array().map(|b| {
            (
                b[0].as_str().unwrap(),
                (b[1].as_str().unwrap(), b[2].as_str().unwrap()),
            )
        });
        let want = case["states"].as_array().unwrap();
        // The fixture's partition is September; other months read as uncommitted (no row, no marker),
        // which the binding decides before calling the kernel — mirror that here.
        for (day, state) in case["days"].as_array().unwrap().iter().zip(want) {
            let date_iso = day[0].as_str().unwrap().to_string();
            let got = if date_iso.starts_with("2026-09") {
                let s = &day_states(
                    &rows,
                    &coverage,
                    &[(date_iso.clone(), day[1].as_i64().unwrap())],
                    expected.as_deref(),
                    bench,
                    market_tz(MarketId::from_code(market).unwrap()),
                )[0];
                (s.present, s.missing.clone(), s.bench_present)
            } else {
                (false, Vec::new(), false)
            };
            let missing: Vec<String> = state[2]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            assert_eq!(
                got,
                (
                    state[1].as_bool().unwrap(),
                    missing,
                    state[3].as_bool().unwrap()
                ),
                "{market} {date_iso} expected={expected:?} bench={bench:?}"
            );
        }
    }
}

#[test]
fn held_bars_match_the_python_original() {
    let fx = fixture();
    let rows = fx["day_states"]["partitions"]["KR"]["rows"]
        .as_array()
        .unwrap();
    let held_rows: Vec<HeldRow<'_>> = rows
        .iter()
        .map(|r| HeldRow {
            instrument_id: r[0].as_str().unwrap(),
            ts_ns: r[2].as_i64().unwrap(),
            close: r[6].as_i64().unwrap(),
            price_scale: r[7].as_i64().unwrap(),
            revision: r[13].as_i64().unwrap(),
        })
        .collect();
    let held = held_bars(&held_rows);
    let want = fx["held_bars"].as_object().unwrap();
    assert_eq!(held.len(), want.len());
    for (ts, slot) in &held {
        let w = want[&ts.to_string()].as_object().unwrap();
        assert_eq!(slot.len(), w.len(), "{ts}");
        for (instrument, bar) in slot {
            let v = w[instrument].as_array().unwrap();
            assert_eq!(
                (bar.close, bar.price_scale, bar.revision),
                (
                    v[0].as_i64().unwrap(),
                    v[1].as_i64().unwrap(),
                    v[2].as_i64().unwrap()
                ),
                "{ts} {instrument}"
            );
        }
    }
}
