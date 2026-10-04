//! `stock_data::kr_derive` against `fixtures/kr_derive_parity.json` — what the Python originals
//! (`derive/kr_highs_lows.py` `derive_rows`, `derive/kr_fear_greed.py` `derive`) produced on the same
//! lake partitions and feature rows (`fixtures/gen_kr_derive_parity.py`). Counts, scores (bit for
//! bit) and `skipped` text must match exactly.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value;
use stock_data::bars_ingest::decimal::Dec;
use stock_data::kr_derive::fear_greed::{self, DERIVED_VERSION, FeatureInput};
use stock_data::kr_derive::highs_lows::{
    BarPoint, BoardQuote, DayEvent, HIGH_ID, HistoryBuilder, LOW_ID, derive_days, history_range,
};

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/kr_derive_parity.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

fn text(v: &Value) -> String {
    v.as_str().expect("string").to_string()
}

/// A recorded float (`repr` text) or null.
fn float_of(v: &Value) -> Option<f64> {
    v.as_str().map(|s| s.parse::<f64>().expect("float repr"))
}

fn assert_row(got: &[Value], want: &Value, what: &str) {
    let want = want.as_array().expect("row");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        if i == 5 {
            let (g, w) = (float_of(g), float_of(w));
            assert_eq!(
                g.map(f64::to_bits),
                w.map(f64::to_bits),
                "{what}: value {g:?} vs {w:?}"
            );
        } else {
            assert_eq!(g, w, "{what}: column {i}");
        }
    }
    assert_eq!(got.len(), want.len(), "{what}: width");
}

#[test]
fn highs_lows_match_python() {
    let fx = fixture();
    for scenario in fx["highs_lows"].as_array().unwrap() {
        let name = scenario["name"].as_str().unwrap();
        let quotes: BTreeMap<String, Vec<BoardQuote>> = scenario["quotes_by_day"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(day, list)| {
                let quotes = list
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|q| BoardQuote {
                        symbol: text(&q[0]),
                        high: Dec::parse(q[1].as_str().unwrap()).unwrap(),
                        low: Dec::parse(q[2].as_str().unwrap()).unwrap(),
                        close: Dec::parse(q[3].as_str().unwrap()).unwrap(),
                        change: Dec::parse(q[4].as_str().unwrap()).unwrap(),
                    })
                    .collect();
                (day.clone(), quotes)
            })
            .collect();
        let (start, end) = history_range(&quotes).unwrap().unwrap();
        let wanted: HashSet<String> = quotes
            .values()
            .flatten()
            .map(|q| q.symbol.clone())
            .collect();
        let mut builder = HistoryBuilder::new(start, end, wanted);
        let partitions = scenario["partitions"].as_object().unwrap();
        for month in HistoryBuilder::month_starts(start, end) {
            let Some(partition) = partitions.get(&month.to_string()) else {
                continue;
            };
            let lineage: Vec<String> = partition["source_revisions"]
                .as_array()
                .unwrap()
                .iter()
                .map(text)
                .collect();
            builder.add_lineage(&lineage).unwrap();
            for row in partition["rows"].as_array().unwrap() {
                let r = row.as_array().unwrap();
                builder.add_row(BarPoint {
                    instrument_id: r[0].as_str().unwrap(),
                    ts_ns: r[2].as_i64().unwrap(),
                    high: r[4].as_i64().unwrap(),
                    low: r[5].as_i64().unwrap(),
                    close: r[6].as_i64().unwrap(),
                    price_scale: r[7].as_i64().unwrap(),
                    revision: r[13].as_i64().unwrap(),
                });
            }
        }
        let history = builder.finish();
        assert_eq!(history.split_labels, 0, "{name}: one label per session");
        let events = derive_days(&quotes, &history).unwrap();
        let now = scenario["now_ns"].as_i64().unwrap();
        let mut rows: Vec<Vec<Value>> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        for event in events {
            match event {
                DayEvent::Skip(line) => skipped.push(line),
                DayEvent::Count { day, count, note } => {
                    let at = scenario["session_open"][&day].as_i64().unwrap();
                    for (id, raw) in [(HIGH_ID, count.highs), (LOW_ID, count.lows)] {
                        rows.push(vec![
                            Value::from("MKT:KR"),
                            Value::from(at),
                            Value::from(id),
                            Value::from("1.0.0"),
                            Value::from("QTY"),
                            Value::Null,
                            Value::from(raw),
                            Value::from(0),
                            Value::from(count.counted),
                            Value::Null,
                            Value::from(now),
                            Value::from("HEALTHY"),
                        ]);
                    }
                    skipped.extend(note);
                }
            }
        }
        let want_rows = scenario["rows"].as_array().unwrap();
        assert_eq!(rows.len(), want_rows.len(), "{name}: row count");
        for (got, want) in rows.iter().zip(want_rows) {
            assert_row(got, want, name);
        }
        assert_eq!(
            serde_json::json!(skipped),
            scenario["skipped"],
            "{name}: skipped"
        );
    }
}

/// One bar per symbol and session date (DAT-6): a session the symbol already holds under another
/// label (the migrated 09:00 row and the KRX board's 10:00 row of 2024-01-02) is counted, not
/// dropped without a trace; a revision under the same label is not a second label; a symbol not
/// wanted is not counted.
#[test]
fn highs_lows_counts_a_second_label_of_a_session() {
    const NS: i64 = 1_000_000_000;
    // 2024-01-02 09:00 KST = 00:00 UTC; 10:00 KST an hour later; 2024-01-03 09:00 a day later.
    let nine = 1_704_153_600 * NS;
    let ten = nine + 3_600 * NS;
    let next = nine + 86_400 * NS;
    let day = |s: &str| s.parse().unwrap();
    let wanted: HashSet<String> = ["005930".to_string()].into();
    let mut builder = HistoryBuilder::new(day("2024-01-01"), day("2024-01-31"), wanted);
    let row = |instrument_id, ts_ns, close, revision| BarPoint {
        instrument_id,
        ts_ns,
        high: close + 100,
        low: close - 100,
        close,
        price_scale: 0,
        revision,
    };
    builder.add_row(row("005930", nine, 78_000, 0));
    builder.add_row(row("005930", nine, 78_100, 1));
    builder.add_row(row("005930", ten, 78_200, 0));
    builder.add_row(row("005930", next, 79_000, 0));
    builder.add_row(row("000660", nine, 140_000, 0));
    builder.add_row(row("000660", ten, 140_500, 0));
    let history = builder.finish();
    assert_eq!(history.split_labels, 1);
}

fn feature_of(v: &Value) -> FeatureInput {
    let r = v.as_array().unwrap();
    FeatureInput {
        instrument_id: r[0].as_str().map(str::to_string),
        ts_ns: r[1].as_i64().unwrap(),
        feature_id: text(&r[2]),
        feature_version: r[3].as_str().map(str::to_string),
        value: float_of(&r[5]),
        value_raw: r[6].as_i64(),
        value_scale: r[7].as_i64(),
        quality: r[11].as_str().map(str::to_string),
    }
}

#[test]
fn fear_greed_matches_python() {
    let fx = fixture();
    for scenario in fx["fear_greed"].as_array().unwrap() {
        let name = scenario["name"].as_str().unwrap();
        let committed: Vec<FeatureInput> = scenario["committed"]
            .as_array()
            .unwrap()
            .iter()
            .map(feature_of)
            .collect();
        let incoming: Vec<FeatureInput> = scenario["incoming"]
            .as_array()
            .unwrap()
            .iter()
            .map(feature_of)
            .collect();
        let opens = scenario["session_open"].as_object().unwrap();
        let mut session_open = |day: &str| {
            opens
                .get(day)
                .and_then(Value::as_i64)
                .ok_or_else(|| day.to_string())
        };
        let out = fear_greed::derive(&committed, &incoming, &mut session_open).unwrap();
        let now = scenario["now_ns"].as_i64().unwrap();
        let want_rows = scenario["rows"].as_array().unwrap();
        assert_eq!(out.rows.len(), want_rows.len(), "{name}: row count");
        for (spec, want) in out.rows.iter().zip(want_rows) {
            let present = spec.value.is_some();
            let got = vec![
                Value::from("MKT:KR"),
                Value::from(spec.ts_ns),
                Value::from(spec.feature_id.clone()),
                Value::from(DERIVED_VERSION),
                Value::from("STAT"),
                spec.value
                    .map_or(Value::Null, |v| Value::from(format!("{v:?}"))),
                Value::Null,
                Value::Null,
                if present {
                    Value::from(spec.sample_n)
                } else {
                    Value::Null
                },
                Value::Null,
                Value::from(now),
                Value::from(
                    spec.quality
                        .unwrap_or(if present { "HEALTHY" } else { "MISSING" }),
                ),
            ];
            assert_row(&got, want, &format!("{name} {}", spec.feature_id));
        }
        assert_eq!(
            serde_json::json!(out.skipped),
            scenario["skipped"],
            "{name}: skipped"
        );
    }
}
