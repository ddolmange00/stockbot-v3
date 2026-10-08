//! `stock_data::bars_ingest` against `fixtures/bars_ingest_parity.json` — the verdicts the Python
//! originals (`normalize/bars.py`, `jobs/ingest_bars.py` `snapshot_for_commit`,
//! `providers/kis_minute.py`) produced on the same inputs (`fixtures/gen_bars_ingest_parity.py`).
//! Rows, counts, lineage and message text must match exactly.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::Value;
use stock_data::bars_ingest::decimal::Dec;
use stock_data::bars_ingest::markers::{
    bar_coverage_of, bar_status_marker, coverage_marker, listed_scope,
};
use stock_data::bars_ingest::merge::{BarRecord, MergedRow, RowSlot, merge_with_committed};
use stock_data::bars_ingest::minute::{MinuteFields, MinuteRecord, TurnoverMode, minute_day};
use stock_data::bars_ingest::rows::{TurnoverIn, bar_ticks};
use stock_data::bars_ingest::scan;
use stock_data::bars_ingest::snapshot::{CommittedGeneration, SnapshotRequest, plan_snapshot};
use stock_data::bars_ingest::{BARS_COLUMNS, IngestError};

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/bars_ingest_parity.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

fn text(v: &Value) -> String {
    v.as_str().expect("string").to_string()
}

fn record_of(list: &[Value]) -> BarRecord {
    BarRecord {
        instrument_id: text(&list[0]),
        market: text(&list[1]),
        ts_ns: list[2].as_i64().unwrap(),
        open: list[3].as_i64().unwrap(),
        high: list[4].as_i64().unwrap(),
        low: list[5].as_i64().unwrap(),
        close: list[6].as_i64().unwrap(),
        price_scale: list[7].as_i64().unwrap() as i32,
        volume: list[8].as_i64().unwrap(),
        turnover: list[9].as_i64(),
        pit_available_at_ns: list[10].as_i64().unwrap(),
        quality: text(&list[11]),
        source_id: text(&list[12]),
        revision: list[13].as_i64().unwrap(),
    }
}

fn slot_of(v: &Value) -> RowSlot {
    if let Some(list) = v.as_array() {
        return RowSlot::Row(record_of(list));
    }
    let dict = v["dict"].as_object().expect("dict row");
    let missing: Vec<String> = BARS_COLUMNS
        .iter()
        .filter(|c| !dict.contains_key(**c))
        .map(|c| (*c).to_string())
        .collect();
    let mut extra: Vec<String> = dict
        .keys()
        .filter(|k| !BARS_COLUMNS.contains(&k.as_str()))
        .cloned()
        .collect();
    extra.sort();
    let bar = match (dict.get("instrument_id"), dict.get("ts_ns")) {
        (Some(Value::String(i)), Some(t)) => t.as_i64().map(|t| (i.clone(), t)),
        _ => None,
    };
    let mut missing = missing;
    missing.sort();
    RowSlot::Malformed {
        missing,
        extra,
        bar,
    }
}

fn row_value(r: &BarRecord) -> Value {
    serde_json::json!([
        r.instrument_id,
        r.market,
        r.ts_ns,
        r.open,
        r.high,
        r.low,
        r.close,
        r.price_scale,
        r.volume,
        r.turnover,
        r.pit_available_at_ns,
        r.quality,
        r.source_id,
        r.revision
    ])
}

fn merged_value(row: &MergedRow, committed: &[RowSlot], fetched: &[RowSlot]) -> Value {
    let record = |slot: &RowSlot| match slot {
        RowSlot::Row(r) => r.clone(),
        RowSlot::Malformed { .. } => panic!("malformed row merged"),
    };
    match row {
        MergedRow::Committed(i) => row_value(&record(&committed[*i])),
        MergedRow::Fetched(i) => row_value(&record(&fetched[*i])),
        MergedRow::Corrected {
            fetched: i,
            revision,
        } => row_value(&BarRecord {
            revision: *revision,
            ..record(&fetched[*i])
        }),
    }
}

fn error_value(err: &IngestError) -> Value {
    let (kind, message) = match err {
        IngestError::Normalize(m) => ("NormalizeError", m.clone()),
        IngestError::Conflict(m) => ("BarConflictError", m.clone()),
        IngestError::Runtime(m) => ("RuntimeError", m.clone()),
        IngestError::InvalidOperation => ("InvalidOperation", String::new()),
    };
    serde_json::json!({"type": kind, "message": message})
}

#[test]
fn merge_matches_python() {
    let fx = fixture();
    for case in fx["merge"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let committed: Vec<RowSlot> = case["committed"]
            .as_array()
            .unwrap()
            .iter()
            .map(slot_of)
            .collect();
        let fetched: Vec<RowSlot> = case["fetched"]
            .as_array()
            .unwrap()
            .iter()
            .map(slot_of)
            .collect();
        match merge_with_committed(&committed, &fetched) {
            Ok(merged) => {
                let want = &case["merged"];
                assert!(!want.is_null(), "{name}: Python raised {}", case["error"]);
                let rows: Vec<Value> = merged
                    .rows
                    .iter()
                    .map(|r| merged_value(r, &committed, &fetched))
                    .collect();
                assert_eq!(Value::Array(rows), want["rows"], "{name}: rows");
                assert_eq!(
                    merged.carried_pit_rows as u64,
                    want["carried_pit_rows"].as_u64().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    merged.added_rows as u64,
                    want["added_rows"].as_u64().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    serde_json::json!(merged.revised),
                    want["revised"],
                    "{name}: revised"
                );
            }
            Err(err) => assert_eq!(error_value(&err), case["error"], "{name}"),
        }
    }
}

#[test]
fn markers_match_python() {
    let fx = fixture();
    let m = &fx["markers"];
    for item in m["coverage_marker"].as_array().unwrap() {
        let a: Vec<String> = item["args"].as_array().unwrap().iter().map(text).collect();
        assert_eq!(
            coverage_marker(&a[0], &a[1], &a[2], &a[3]),
            text(&item["marker"])
        );
    }
    for item in m["listed_scope"].as_array().unwrap() {
        let symbols: Vec<String> = item["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        assert_eq!(listed_scope(&symbols), text(&item["scope"]), "{symbols:?}");
    }
    for item in m["bar_status_marker"].as_array().unwrap() {
        let a: Vec<String> = item["args"].as_array().unwrap().iter().map(text).collect();
        match bar_status_marker(&a[0], &a[1], &a[2], &a[3]) {
            Ok(marker) => assert_eq!(marker, text(&item["marker"])),
            Err(err) => assert_eq!(error_value(&err), item["error"]),
        }
    }
    for item in m["bar_coverage_of"].as_array().unwrap() {
        let entries: Vec<String> = item["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        match bar_coverage_of(&entries) {
            Ok(parsed) => {
                let mut sorted_coverage = parsed.coverage.clone();
                sorted_coverage.sort();
                let mut sorted_statuses = parsed.statuses.clone();
                sorted_statuses.sort();
                let coverage: Vec<Value> = sorted_coverage
                    .iter()
                    .map(|((tf, day), sources)| {
                        let sources: Vec<Value> = sources
                            .iter()
                            .map(|(s, c)| serde_json::json!([s, c]))
                            .collect();
                        serde_json::json!([tf, day, sources])
                    })
                    .collect();
                let statuses: Vec<Value> = sorted_statuses
                    .iter()
                    .map(|((tf, day, inst), st)| serde_json::json!([tf, day, inst, st]))
                    .collect();
                assert_eq!(Value::Array(coverage), item["coverage"], "{entries:?}");
                assert_eq!(Value::Array(statuses), item["statuses"], "{entries:?}");
            }
            Err(err) => assert_eq!(error_value(&err), item["error"], "{entries:?}"),
        }
    }
}

#[test]
fn bars_row_matches_python() {
    let fx = fixture();
    for case in fx["bars_row"].as_array().unwrap() {
        let prices = case["prices"].as_array().unwrap();
        if prices.iter().any(Value::is_null) {
            // The missing-key check is the binding's (a mapping without `close`).
            continue;
        }
        let prices: [Dec; 4] =
            std::array::from_fn(|i| Dec::parse(prices[i].as_str().unwrap()).unwrap());
        let turnover = match case["turnover"].as_array() {
            None => TurnoverIn::None,
            Some(spec) if spec[0] == "int" => {
                TurnoverIn::Ticks(i128::from(spec[1].as_i64().unwrap()))
            }
            Some(spec) => TurnoverIn::Decimal(Dec::parse(spec[1].as_str().unwrap()).unwrap()),
        };
        let id = text(&case["instrument_id"]);
        match bar_ticks(&id, &prices, &turnover) {
            Ok(ticks) => {
                let row = serde_json::json!([
                    id,
                    case["market"],
                    case["ts_ns"],
                    ticks.prices[0] as i64,
                    ticks.prices[1] as i64,
                    ticks.prices[2] as i64,
                    ticks.prices[3] as i64,
                    ticks.price_scale,
                    case["volume"],
                    ticks.turnover.map(|t| t as i64),
                    case["pit_available_at_ns"],
                    case["quality"],
                    case["source_id"],
                    case["revision"]
                ]);
                assert_eq!(row, case["row"], "{id}");
            }
            Err(err) => assert_eq!(error_value(&err), case["error"], "{id}"),
        }
    }
}

#[test]
fn snapshot_plan_matches_python() {
    let fx = fixture();
    for case in fx["snapshot"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let rows: Vec<RowSlot> = case["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(slot_of)
            .collect();
        let revisions: Vec<String> = case["revisions"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        let statuses: Vec<(String, String)> = case["statuses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (text(&p[0]), text(&p[1])))
            .collect();
        let extra: Vec<String> = case["extra_markers"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        let coverage = case["coverage"].as_str().map(str::to_string);
        let committed = case["committed"].as_object().map(|c| CommittedGeneration {
            generation: c["generation"].as_u64().unwrap(),
            rows: c["rows"].as_array().unwrap().iter().map(slot_of).collect(),
            source_revisions: c["source_revisions"]
                .as_array()
                .unwrap()
                .iter()
                .map(text)
                .collect(),
            quarantined: Vec::new(),
        });
        let request = SnapshotRequest {
            timeframe: case["timeframe"].as_str().unwrap(),
            date_iso: case["date"].as_str().unwrap(),
            day_ts: case["day_ts"].as_i64().unwrap(),
            rows: &rows,
            revisions: &revisions,
            current: case["current"].as_i64(),
            id_scheme: case["id_scheme"].as_str().unwrap(),
            coverage: coverage.as_deref(),
            statuses: &statuses,
            extra_markers: &extra,
        };
        match plan_snapshot(&request, committed.as_ref()) {
            Ok(plan) => {
                let want = &case["snapshot"];
                assert!(!want.is_null(), "{name}: Python raised {}", case["error"]);
                let committed_rows = committed
                    .as_ref()
                    .map(|c| c.rows.clone())
                    .unwrap_or_default();
                let got_rows: Vec<Value> = plan
                    .rows
                    .iter()
                    .map(|r| merged_value(r, &committed_rows, &rows))
                    .collect();
                assert_eq!(Value::Array(got_rows), want["rows"], "{name}: rows");
                assert_eq!(
                    serde_json::json!(plan.source_revisions),
                    want["source_revisions"],
                    "{name}: lineage"
                );
                assert_eq!(
                    plan.carried_pit_rows as u64,
                    want["carried_pit_rows"].as_u64().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    plan.added_rows as u64,
                    want["added_rows"].as_u64().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    serde_json::json!(plan.expected_prev),
                    want["expected_prev"],
                    "{name}: expected_prev"
                );
                assert_eq!(
                    serde_json::json!(plan.revised),
                    want["revised"],
                    "{name}: revised"
                );
                // Recorded only by the cases written after 2026-10-07 (skip-and-count); absent = none.
                let conflicts = want
                    .get("no_trade_conflicts")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!([]));
                assert_eq!(
                    serde_json::json!(plan.no_trade_conflicts),
                    conflicts,
                    "{name}: no_trade_conflicts"
                );
            }
            Err(err) => assert_eq!(error_value(&err), case["error"], "{name}"),
        }
    }
}

// ── minute ───────────────────────────────────────────────────────────────

/// `decimal_of` (the provider's parse, emulated for the test's inputs).
fn decimal_of(raw: &str, what: &str) -> Result<Dec, String> {
    let cleaned: String = raw.replace(',', "");
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return Err(format!("{what} 가 비어 있다"));
    }
    Dec::parse(cleaned).map_err(|_| format!("{what} 가 수치가 아니다: '{raw}'"))
}

fn integer_of(raw: &str, what: &str) -> Result<i64, String> {
    let value = decimal_of(raw, what)?;
    let Dec::Finite {
        negative,
        coefficient,
        exponent,
    } = value
    else {
        return Err(format!("{what} 가 정수가 아니다: '{raw}'"));
    };
    let mut c = coefficient;
    let mut e = exponent;
    while e < 0 && c % 10 == 0 && c != 0 {
        c /= 10;
        e += 1;
    }
    if e < 0 && c != 0 {
        return Err(format!("{what} 가 정수가 아니다: '{raw}'"));
    }
    let magnitude = if e > 0 { c * 10u128.pow(e as u32) } else { c };
    let v = magnitude as i64;
    Ok(if negative { -v } else { v })
}

fn s(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn local_ns(tz: chrono_tz::Tz, ymd: &str, hms: &str) -> i64 {
    let naive = NaiveDateTime::parse_from_str(&format!("{ymd}{hms}"), "%Y%m%d%H%M%S").unwrap();
    tz.from_local_datetime(&naive).single().unwrap().timestamp() * 1_000_000_000
}

fn fields_of(row: &Value, location: &str, keys: [&str; 5]) -> Result<MinuteFields, String> {
    let mut prices = Vec::new();
    for key in &keys[..4] {
        prices.push(decimal_of(&s(row, key), &format!("{location} {key}"))?);
    }
    let volume = integer_of(&s(row, keys[4]), &format!("{location} {}", keys[4]))?;
    Ok(MinuteFields {
        prices: [prices[0], prices[1], prices[2], prices[3]],
        volume,
    })
}

fn minute_rows(
    case: &Value,
    bars: &[stock_data::bars_ingest::minute::MinuteBar],
    source: &str,
) -> Value {
    let rows: Vec<Value> = bars
        .iter()
        .map(|b| {
            serde_json::json!([
                case["symbol"],
                case["market"],
                b.ts_ns,
                b.ticks.prices[0] as i64,
                b.ticks.prices[1] as i64,
                b.ticks.prices[2] as i64,
                b.ticks.prices[3] as i64,
                b.ticks.price_scale,
                b.volume,
                b.ticks.turnover.map(|t| t as i64),
                b.pit_available_at_ns,
                if b.degraded { "DEGRADED" } else { "HEALTHY" },
                source,
                0
            ])
        })
        .collect();
    Value::Array(rows)
}

#[test]
fn minute_assembly_matches_python() {
    let fx = fixture();
    for case in fx["minute"].as_array().unwrap() {
        let day = NaiveDate::parse_from_str(case["day"].as_str().unwrap(), "%Y-%m-%d").unwrap();
        let ymd = day.format("%Y%m%d").to_string();
        let symbol = text(&case["symbol"]);
        let page = case["pages"][0].as_array().unwrap();
        let (records, mode, source) = if case["market"] == "KR" {
            let fetched = 1_800_000_000_000_001_000i64;
            let mut by_label: BTreeMap<String, &Value> = BTreeMap::new();
            for row in page {
                let label = s(row, "stck_cntg_hour");
                if s(row, "stck_bsop_date") == ymd
                    && label.len() == 6
                    && label.bytes().all(|b| b.is_ascii_digit())
                {
                    by_label.entry(label).or_insert(row);
                }
            }
            let records: Vec<MinuteRecord> = by_label
                .iter()
                .map(|(label, row)| {
                    let location = format!("{symbol} {ymd} {label}");
                    let acml = s(row, "acml_tr_pbmn");
                    MinuteRecord {
                        location: location.clone(),
                        ts_ns: local_ns(chrono_tz::Asia::Seoul, &ymd, label),
                        fetched_at_ns: fetched,
                        amount: if acml.is_empty() {
                            Ok(None)
                        } else {
                            decimal_of(&acml, &format!("{location} acml_tr_pbmn")).map(Some)
                        },
                        fields: fields_of(
                            row,
                            &location,
                            [
                                "stck_oprc",
                                "stck_hgpr",
                                "stck_lwpr",
                                "stck_prpr",
                                "cntg_vol",
                            ],
                        ),
                    }
                })
                .collect();
            (
                records,
                TurnoverMode::Cumulative,
                "kis_domestic_minute_history",
            )
        } else {
            let fetched = 1_900_000_000_000_001_000i64;
            let mut by_key: BTreeMap<(String, String), &Value> = BTreeMap::new();
            for row in page {
                let (d, t) = (s(row, "xymd"), s(row, "xhms"));
                if d.len() == 8 && t.len() == 6 {
                    by_key.entry((d, t)).or_insert(row);
                }
            }
            let records: Vec<MinuteRecord> = by_key
                .iter()
                .filter(|((d, t), _)| *d == ymd && t.as_str() >= "093000" && t.as_str() < "160000")
                .map(|((_, hms), row)| {
                    let location = format!("NAS:{symbol} {ymd} {hms}");
                    let amount = s(row, "eamt");
                    MinuteRecord {
                        location: location.clone(),
                        ts_ns: local_ns(chrono_tz::America::New_York, &ymd, hms),
                        fetched_at_ns: fetched,
                        amount: if amount.is_empty() {
                            Ok(None)
                        } else {
                            decimal_of(&amount, &format!("{location} eamt")).map(Some)
                        },
                        fields: fields_of(row, &location, ["open", "high", "low", "last", "evol"]),
                    }
                })
                .collect();
            (records, TurnoverMode::PerMinute, "kis_overseas_minute")
        };
        let out = minute_day(&records, mode).expect("no InvalidOperation in the fixture");
        let mut want = case["result"].clone();
        if case["market"] == "US" {
            // The frozen golden was recorded under the blanket rule (every US row DEGRADED).
            // Since 2026-10-05 a US row's quality is the turnover check alone
            // (`stock_data::volume_basis`): HEALTHY exactly when the kernel kept a turnover.
            // Everything else the golden pins — rows, ticks, turnover, dropped — is unchanged.
            let mut degraded = 0u64;
            for row in want["rows"].as_array_mut().unwrap() {
                let healthy = !row[9].is_null();
                degraded += u64::from(!healthy);
                row[11] = Value::from(if healthy { "HEALTHY" } else { "DEGRADED" });
            }
            want["degraded"] = Value::from(degraded);
        }
        let want = &want;
        assert_eq!(
            minute_rows(case, &out.bars, source),
            want["rows"],
            "{}: rows",
            case["name"]
        );
        assert_eq!(
            serde_json::json!(out.dropped),
            want["dropped"],
            "{}: dropped",
            case["name"]
        );
        assert_eq!(
            out.degraded as u64,
            want["degraded"].as_u64().unwrap(),
            "{}",
            case["name"]
        );
    }
}

/// The shape of the 2026-10-05 raw probe (`HHDFS76950200`, AAPL NAS 2026-10-02): 15:59 ·
/// 16:00:00 — the closing cross, an order of magnitude above its neighbours — · 16:01. The 16:00
/// row is the regular session's last minute and a `HEALTHY` bar; 16:01 is the after-market.
#[test]
fn the_closing_cross_minute_is_a_regular_healthy_bar() {
    use stock_data::calendar::session::local_minute;
    use stock_data::volume_basis::{MinuteSession, minute_session, standard_close};
    use stock_domain::market::MarketId;

    let ymd = "20261002";
    // (label, open, high, low, last, evol, eamt)
    let page = [
        (
            "155900",
            "257.10",
            "257.30",
            "257.00",
            "257.20",
            501_129i64,
            "128895000.00",
        ),
        (
            "160000",
            "257.20",
            "257.20",
            "257.20",
            "257.20",
            7_981_514,
            "2052845400.80",
        ),
        (
            "160100",
            "257.15",
            "257.25",
            "257.10",
            "257.20",
            1_313,
            "337668.00",
        ),
    ];
    let close = standard_close(MarketId::Us, false);
    let mut sessions = Vec::new();
    let mut records = Vec::new();
    for (label, o, h, l, c, volume, eamt) in page {
        let ts_ns = local_ns(chrono_tz::America::New_York, ymd, label);
        let local = local_minute(ts_ns, chrono_tz::America::New_York);
        let session = minute_session(
            MarketId::Us,
            u32::from(local.minutes_since_midnight()) * 60,
            close,
        );
        sessions.push(session);
        if session != Some(MinuteSession::Regular) {
            continue;
        }
        let location = format!("NAS:AAPL {ymd} {label}");
        records.push(MinuteRecord {
            location: location.clone(),
            ts_ns,
            fetched_at_ns: 1_900_000_000_000_000_000,
            amount: decimal_of(eamt, "eamt").map(Some),
            fields: Ok(MinuteFields {
                prices: [o, h, l, c].map(|p| decimal_of(p, "price").unwrap()),
                volume,
            }),
        });
    }
    assert_eq!(
        sessions,
        [
            Some(MinuteSession::Regular),
            Some(MinuteSession::Regular),
            Some(MinuteSession::After)
        ]
    );
    let out = minute_day(&records, TurnoverMode::PerMinute).unwrap();
    assert_eq!(out.bars.len(), 2);
    assert_eq!(out.degraded, 0);
    let cross = out.bars[1];
    assert_eq!(
        cross.ts_ns,
        local_ns(chrono_tz::America::New_York, ymd, "160000")
    );
    assert_eq!(cross.volume, 7_981_514);
    assert!(!cross.degraded);
    assert!(out.dropped.is_empty());
}

// ── partition scans (`fixtures/bars_scan_parity.json`) ──────────────────

fn scan_fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/bars_scan_parity.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

fn scan_rows(rows: &Value) -> Vec<scan::ScanRow<'_>> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| scan::ScanRow {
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
fn partition_scans_match_python() {
    let fx = scan_fixture();
    // top_turnover: the script walks back up to three month anchors; the fixture lake has 2026-09.
    let ranking = &fx["turnover_ranking"];
    let rows = scan_rows(&ranking["rows"]);
    for case in ranking["top_turnover"].as_array().unwrap() {
        let end = NaiveDate::parse_from_str(case["end"].as_str().unwrap(), "%Y-%m-%d").unwrap();
        let count = case["count"].as_u64().unwrap() as usize;
        let limit_ns = chrono_tz::Asia::Seoul
            .from_local_datetime(&end.and_hms_opt(23, 59, 0).unwrap())
            .single()
            .unwrap()
            .timestamp()
            * 1_000_000_000;
        let mut picked: Vec<String> = Vec::new();
        for month_back in 0..3i64 {
            let first = end.with_day(1).unwrap();
            let anchor = (first - chrono::Duration::days(31 * month_back))
                .with_day(1)
                .unwrap();
            if anchor != NaiveDate::from_ymd_opt(2026, 9, 1).unwrap() {
                continue; // no generation in the fixture lake
            }
            let Some(ranked) = scan::turnover_ranking(&rows, limit_ns) else {
                continue;
            };
            picked = ranked
                .into_iter()
                .map(|(s, _)| s)
                .filter(|s| s.len() == 6 && s.chars().all(char::is_alphanumeric))
                .take(count)
                .collect();
            break;
        }
        assert_eq!(serde_json::json!(picked), case["picked"], "{case}");
    }
    let held = &fx["held_symbols"];
    let mut symbols: Vec<String> = scan::instruments(&scan_rows(&held["rows"]))
        .into_iter()
        .collect();
    symbols.sort();
    assert_eq!(serde_json::json!(symbols), held["held"]);
    let other = &fx["other_sources"];
    let mut last = std::collections::HashMap::new();
    for day in other["date_order"].as_array().unwrap() {
        let partition = &other["partitions"][day.as_str().unwrap()];
        if partition.is_null() {
            continue;
        }
        scan::last_ts_of_other_sources(
            &scan_rows(partition),
            other["source_id"].as_str().unwrap(),
            &mut last,
        );
    }
    let last: BTreeMap<String, i64> = last.into_iter().collect();
    assert_eq!(serde_json::json!(last), other["last"]);
    let mut held_sep: Vec<Value> =
        scan::bar_sources(&scan_rows(&other["partitions"]["2026-09-01"]))
            .into_iter()
            .map(|((i, t), s)| serde_json::json!([i, t, s]))
            .collect();
    held_sep.sort_by_key(|v| v.to_string());
    assert_eq!(Value::Array(held_sep), other["held_sep"]);
}

/// 2026-10-08: KIS's US `eamt` is whole dollars, so a flat thin-name minute's exact average is
/// almost never its price. The US kernel tolerates one dollar of turnover either way — the bar
/// is `HEALTHY` with its turnover kept — while an average outside the bar by more than that is
/// still `DEGRADED`, and KR's cumulative chain keeps the exact check.
#[test]
fn a_us_minute_tolerates_one_dollar_of_turnover_and_kr_stays_exact() {
    let dec = |text: &str| Dec::parse(text).expect("a decimal");
    let record = |label: &str, price: &str, volume: i64, amount: &str| MinuteRecord {
        location: format!("NAS:THIN 20261006 {label}"),
        ts_ns: 1_800_000_000_000_000_000,
        fetched_at_ns: 1_800_000_000_000_001_000,
        amount: Ok(Some(dec(amount))),
        fields: Ok(MinuteFields {
            prices: [dec(price), dec(price), dec(price), dec(price)],
            volume,
        }),
    };
    // 12.3456 × 7 = 86.4192 USD.
    let us = minute_day(
        &[
            record("100000", "12.3456", 7, "86"),
            record("100100", "12.3456", 7, "85.4192"),
            record("100200", "12.3456", 7, "85.4191"),
            record("100300", "12.3456", 7, "84"),
            record("100400", "12.3456", 7, "87.4192"),
            record("100500", "12.3456", 7, "87.4193"),
        ],
        TurnoverMode::PerMinute,
    )
    .expect("a day");
    let degraded: Vec<bool> = us.bars.iter().map(|bar| bar.degraded).collect();
    assert_eq!(
        degraded,
        [false, false, true, true, false, true],
        "whole-dollar turnover kept; more than a dollar outside the bar is not"
    );
    assert_eq!(us.degraded, 3);

    // KR: the cumulative chain's minute turnover is exact — 70,000 × 3 = 210,000 won.
    let kr_record = |label: &str, cumulative: &str| MinuteRecord {
        location: format!("005930 20261006 {label}"),
        ts_ns: 1_800_000_000_000_000_000,
        fetched_at_ns: 1_800_000_000_000_001_000,
        amount: Ok(Some(dec(cumulative))),
        fields: Ok(MinuteFields {
            prices: [dec("70000"), dec("70000"), dec("70000"), dec("70000")],
            volume: 3,
        }),
    };
    let kr = minute_day(
        &[kr_record("090000", "210000"), kr_record("090100", "420001")],
        TurnoverMode::Cumulative,
    )
    .expect("a day");
    assert_eq!(
        kr.bars.iter().map(|bar| bar.degraded).collect::<Vec<_>>(),
        [false, true],
        "one won off the exact turnover is DEGRADED in KR"
    );
}
