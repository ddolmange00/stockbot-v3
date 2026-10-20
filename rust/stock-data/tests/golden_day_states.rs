//! `stock_data::bars_ingest::scan::{day_states, held_bars}` against `fixtures/day_states_parity.json` —
//! the verdicts `scripts/ops/ingest_daily.py` `day_states` and `scripts/ops/backfill_krx_board.py`
//! `held_bars` produced on the same committed partitions (`fixtures/gen_day_states_parity.py`).

use std::collections::BTreeSet;

use serde_json::Value;
use stock_data::bars_ingest::markers::bar_coverage_of;
use stock_data::bars_ingest::scan::{
    HeldRow, ScanRow, day_states, held_bars, provider_collections,
};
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
        &BTreeSet::new(),
        &[
            ("2024-01-02".to_string(), OPEN_1000),
            (
                "2024-01-03".to_string(),
                OPEN_1000 + 86_400_000_000_000 - 3_600_000_000_000,
            ),
        ],
        Some(&universe),
        None,
        &[],
        market_tz(MarketId::Kr),
    );
    assert!(states[0].present, "the 09:00 row holds the session");
    assert_eq!(states[0].missing, vec!["000200".to_string()]);
    assert!(!states[1].present);
}

/// Review E4-1: a KRX run whose KOSDAQ board answered nothing commits the KOSPI board's rows and its
/// two board revisions without the day's `coverage:` marker. That day is partial — not present, so the
/// daily ingest takes it again — while a migrated day (rows, no provider revision), a day the
/// benchmark alone collected, and the same day once a later run covered it read as before.
#[test]
fn a_day_collected_without_its_marker_is_taken_again() {
    const OPEN: i64 = 1_789_344_000_000_000_000; // 2026-09-14 09:00 KST
    const DAY: i64 = 86_400_000_000_000;
    let row = |id, ts_ns, source_id| ScanRow {
        instrument_id: id,
        ts_ns,
        price_scale: 0,
        turnover: None,
        quality: "HEALTHY",
        source_id,
        revision: 0,
    };
    let rows = [
        row("005930", OPEN, "krx_openapi"), // partial day: KOSPI board only
        row("005930", OPEN + DAY, "krx_openapi"), // covered day
        row("000100", OPEN + 2 * DAY, "krx_daily_history"), // migrated day
        row("KOSPI", OPEN + 3 * DAY, "kis_index_daily"), // benchmark only
    ];
    let mut lineage: Vec<String> = [
        "krx_openapi:2026-09-14:sto/ksq_bydd_trd:aa",
        "krx_openapi:2026-09-14:sto/stk_bydd_trd:bb",
        "krx_openapi:2026-09-15:sto/ksq_bydd_trd:cc",
        "krx_openapi:2026-09-15:sto/stk_bydd_trd:dd",
        "coverage:D1:2026-09-15:krx_openapi:ALL",
        "legacy-chart-series:000100-1d-2026",
        "kis_index_daily:2026-09-17:uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice:ee",
        "coverage:D1:2026-09-17:kis_index_daily:LISTED:1:aea7469cd13882b1",
        "id-scheme:raw",
    ]
    .map(str::to_string)
    .to_vec();
    lineage.sort();
    let days: Vec<(String, i64)> = (0..4)
        .map(|i| (format!("2026-09-{}", 14 + i), OPEN + i * DAY))
        .collect();
    let bench = Some(("KOSPI", ("kis_index_daily", "LISTED:1:aea7469cd13882b1")));
    let tz = market_tz(MarketId::Kr);
    let read = |lineage: &[String]| {
        let coverage = bar_coverage_of(lineage).unwrap();
        day_states(
            &rows,
            &coverage,
            &provider_collections(lineage),
            &days,
            None,
            bench,
            &[],
            tz,
        )
        .iter()
        .map(|s| (s.present, s.bench_present))
        .collect::<Vec<_>>()
    };
    assert_eq!(
        read(&lineage),
        vec![(false, false), (true, false), (true, false), (false, true)],
        "partial · covered · migrated · benchmark only"
    );
    // The benchmark collected a day it has no bar for: the stock day stays as its own lineage says.
    let mut bench_gap = lineage.clone();
    bench_gap.push("kis_index_daily:2026-09-16:uapi/x:ff".to_string());
    assert_eq!(read(&bench_gap)[2], (true, false));
    // A later run covered the partial day: the old revisions stay in the union, the marker decides.
    lineage.push("coverage:D1:2026-09-14:krx_openapi:ALL".to_string());
    lineage.sort();
    assert_eq!(read(&lineage)[0], (true, false));
    assert_eq!(
        provider_collections(&lineage)
            .into_iter()
            .collect::<Vec<_>>(),
        [
            ("2026-09-14", "krx_openapi"),
            ("2026-09-15", "krx_openapi"),
            ("2026-09-17", "kis_index_daily"),
        ]
        .map(|(d, s)| (d.to_string(), s.to_string()))
        .to_vec(),
        "markers, the scheme and the migrated lineage are not collections"
    );
}

/// 2026-10-20 08:15: the sector-index ingest had written its 46 `kis_index_daily` rows of
/// 2026-10-19 and one `coverage:D1:2026-10-19:kis_index_daily:LISTED:1:<index>` marker per index
/// into October; with only the benchmark (KOSPI) set aside those markers read as stock coverage and
/// the KR stock ingest skipped the day ("이미 있다") with no stock bar of it in the lake. The other
/// indexes' rows, markers and `MISSING` statuses are index evidence too: the day is not present
/// until a stock source covers it, and the KRX day the next morning reads present as before.
#[test]
fn index_rows_and_markers_do_not_hold_a_stock_day() {
    const OPEN: i64 = 1_792_368_000_000_000_000; // 2026-10-19 09:00 KST
    const DAY: i64 = 86_400_000_000_000;
    let row = |id, ts_ns, source_id| ScanRow {
        instrument_id: id,
        ts_ns,
        price_scale: 2,
        turnover: None,
        quality: "HEALTHY",
        source_id,
        revision: 0,
    };
    let rows = [
        row("KOSPI", OPEN, "kis_index_daily"),
        row("KOSDAQ", OPEN, "kis_index_daily"),
        row("KRIDX0005", OPEN, "kis_index_daily"),
        row("KRIDX1006", OPEN, "kis_index_daily"),
        row("005930", OPEN - 3 * DAY, "krx_openapi"), // 10-16, the last stock day
    ];
    let mut lineage: Vec<String> = [
        "kis_index_daily:2026-10-19:index-daily:0001:20261019:aa",
        "kis_index_daily:2026-10-19:index-daily:1001:20261019:bb",
        "kis_index_daily:2026-10-19:index-daily:0005:20261019:cc",
        "kis_index_daily:2026-10-19:index-daily:1006:20261019:dd",
        "coverage:D1:2026-10-19:kis_index_daily:LISTED:1:k0001",
        "coverage:D1:2026-10-19:kis_index_daily:LISTED:1:k1001",
        "coverage:D1:2026-10-19:kis_index_daily:LISTED:1:k0005",
        "coverage:D1:2026-10-19:kis_index_daily:LISTED:1:k1006",
        "bar-status:D1:2026-10-19:MISSING:KRIDX1006",
    ]
    .map(str::to_string)
    .to_vec();
    lineage.sort();
    let bench = Some(("KOSPI", ("kis_index_daily", "LISTED:1:k0001")));
    let indexes = [
        ("KOSDAQ", ("kis_index_daily", "LISTED:1:k1001")),
        ("KRIDX0005", ("kis_index_daily", "LISTED:1:k0005")),
        ("KRIDX1006", ("kis_index_daily", "LISTED:1:k1006")),
    ];
    let days = [("2026-10-19".to_string(), OPEN)];
    let tz = market_tz(MarketId::Kr);
    let read = |lineage: &[String], rows: &[ScanRow<'_>], indexes: &[(&str, (&str, &str))]| {
        let coverage = bar_coverage_of(lineage).unwrap();
        day_states(
            rows,
            &coverage,
            &provider_collections(lineage),
            &days,
            None,
            bench,
            indexes,
            tz,
        )
        .remove(0)
    };
    // Before `indexes`: the other indexes' markers read as stock coverage — the 2026-10-20 skip.
    assert!(read(&lineage, &rows, &[]).present);
    let state = read(&lineage, &rows, &indexes);
    assert!(!state.present, "index bars alone do not hold the stock day");
    assert!(state.bench_present);
    assert!(
        state.missing.is_empty(),
        "an index MISSING status is no stock to refetch"
    );
    // The KRX boards land: the day is present.
    let mut covered = lineage.clone();
    covered.extend(
        [
            "krx_openapi:2026-10-19:sto/stk_bydd_trd:ee",
            "krx_openapi:2026-10-19:sto/ksq_bydd_trd:ff",
            "coverage:D1:2026-10-19:krx_openapi:ALL",
        ]
        .map(str::to_string),
    );
    covered.sort();
    let mut with_stock = rows.to_vec();
    with_stock.push(row("005930", OPEN, "krx_openapi"));
    assert!(read(&covered, &with_stock, &indexes).present);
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
        let collected = provider_collections(&lineage);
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
                    &collected,
                    &[(date_iso.clone(), day[1].as_i64().unwrap())],
                    expected.as_deref(),
                    bench,
                    &[],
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
