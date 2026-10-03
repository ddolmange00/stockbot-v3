//! Golden (CLEAN-5): the KR market breadth that replaced the per-date JSON ledger path, pinned
//! to the Python originals recorded in `fixtures/kr_breadth_parity.json`
//! (`fixtures/gen_kr_breadth_parity.py`, FROZEN):
//!
//! * `compute_market_breadth` (`stock_data::market_breadth`) — every case, field for field;
//! * `_hhi` (`concentration_hhi`) — every case;
//! * the KR guard — `kr_limit_jump` (the dated KRX limit) against the old fixed `±31 %`
//!   (`kr_corporate_action_jump`): equal where the fixture says the rules agree, and the
//!   documented difference (`dated_spec`) where they do not;
//! * the composition `build_breadth_from_cache` performed — per board, every member fed to the
//!   internals accumulator; the KR-wide snapshot over the members with an anchor bar; the
//!   per-board HHI of their caps (official cap of the session, else the value master's) — with
//!   `kr_limit_jump` as the guard. Without a jump in the panel (`build`) every number equals the
//!   Python output. With a 2:1 split (`build_split`) the JSON reader dropped the symbol
//!   entirely; here it stays (its 10-session windows start after the split), which is the stated
//!   difference: one more KOSPI member, one fewer absent.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::breadth::{
    BreadthField, BreadthInternalsAccumulator, BreadthInternalsParams, BreadthInternalsSnapshot,
    CaJump, kr_limit_jump,
};
use stock_data::market_breadth::{
    BreadthMember, MarketBreadthParams, MarketBreadthSnapshot, compute_market_breadth,
    concentration_hhi,
};
use stock_domain::numeric::Fixed;

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/kr_breadth_parity.json"
    );
    let text = std::fs::read_to_string(path).expect("fixture present");
    serde_json::from_str(&text).expect("fixture parses")
}

fn num(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}

fn snapshot_json(snapshot: Option<MarketBreadthSnapshot>) -> Value {
    match snapshot {
        None => Value::Null,
        Some(s) => json!({
            "advance_count": s.advance_count,
            "decline_count": s.decline_count,
            "unchanged_count": s.unchanged_count,
            "advance_decline_ratio": s.advance_decline_ratio,
            "top_n_concentration_pct": s.top_n_concentration_pct,
            "member_count": s.member_count,
            "health": s.health.code(),
            "is_bullish": s.is_bullish(),
            "is_bearish": s.is_bearish(),
        }),
    }
}

fn flat_json(snapshot: &BreadthInternalsSnapshot) -> Value {
    let mut out = serde_json::Map::new();
    for (key, field) in snapshot.to_flat_dict() {
        let value = match field {
            BreadthField::Session(s) => Value::String(s),
            BreadthField::Count(n) => json!(n),
            BreadthField::Stat(v) => json!(v),
            BreadthField::Reasons(lines) => json!(lines),
        };
        out.insert(key, value);
    }
    Value::Object(out)
}

#[test]
fn market_breadth_matches_python() {
    let doc = fixture();
    let params = MarketBreadthParams::default();
    for case in doc["market_breadth"].as_array().expect("cases") {
        let members: Vec<BreadthMember> = case["members"]
            .as_array()
            .expect("members")
            .iter()
            .map(|m| BreadthMember {
                open: num(&m[0]),
                close: num(&m[1]),
                market_cap: num(&m[2]),
            })
            .collect();
        let got = snapshot_json(compute_market_breadth(&members, &params));
        assert_eq!(got, case["expected"], "case {}", case["name"]);
    }
}

#[test]
fn hhi_matches_python() {
    let doc = fixture();
    for case in doc["hhi"].as_array().expect("cases") {
        let caps: Vec<f64> = case["caps"]
            .as_array()
            .expect("caps")
            .iter()
            .map(num)
            .collect();
        assert_eq!(
            json!(concentration_hhi(&caps)),
            case["expected"],
            "caps {}",
            case["caps"]
        );
    }
}

#[test]
fn dated_limit_against_the_fixed_ratio() {
    let doc = fixture();
    let mut differences = 0;
    for case in doc["ca_guard"].as_array().expect("cases") {
        let series: Vec<(NaiveDate, f64)> = case["series"]
            .as_array()
            .expect("series")
            .iter()
            .map(|p| {
                (
                    NaiveDate::parse_from_str(p[0].as_str().expect("date"), "%Y-%m-%d")
                        .expect("iso date"),
                    num(&p[1]),
                )
            })
            .collect();
        let dated = kr_limit_jump(&series);
        assert_eq!(json!(dated), case["dated_spec"], "case {}", case["name"]);
        if case["old"] != case["dated_spec"] {
            differences += 1;
        }
    }
    // between the limit and ±31 % (up and down) since 2015-06-15, and a ±15–30 % move before.
    assert_eq!(differences, 3);
}

struct Built {
    boards: BTreeMap<String, Option<BreadthInternalsSnapshot>>,
    snapshot: Option<MarketBreadthSnapshot>,
    hhi: BTreeMap<String, Option<f64>>,
    with_anchor: usize,
    scanned: usize,
}

fn compose(case: &Value) -> Built {
    let sessions: Vec<NaiveDate> = case["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .map(|s| NaiveDate::parse_from_str(s.as_str().expect("day"), "%Y%m%d").expect("day"))
        .collect();
    let anchor = *sessions.last().expect("anchor");
    let p = &case["params"];
    let windows: Vec<usize> = p["ma_windows"]
        .as_array()
        .expect("windows")
        .iter()
        .map(|w| w.as_u64().expect("window") as usize)
        .collect();
    let params = BreadthInternalsParams::new(
        &windows,
        p["high_low_window"].as_u64().expect("hl") as usize,
        p["ad_smoothing_sessions"].as_u64().expect("smoothing") as usize,
        p["min_members"].as_u64().expect("min") as usize,
        num(&p["min_window_coverage"]),
    )
    .expect("params");
    let guard: CaJump<'_> = &kr_limit_jump;
    let symbols = case["symbols"].as_object().expect("symbols");
    let mut built = Built {
        boards: BTreeMap::new(),
        snapshot: None,
        hhi: BTreeMap::new(),
        with_anchor: 0,
        scanned: 0,
    };
    let mut members = Vec::new();
    for board in ["KOSPI", "KOSDAQ"] {
        let mut accumulator =
            BreadthInternalsAccumulator::new(&sessions, params.clone(), Some(guard)).expect("axis");
        let mut caps = Vec::new();
        for (code, spec) in symbols {
            if spec["board"] != board {
                continue;
            }
            built.scanned += 1;
            let bars: Vec<(NaiveDate, Bar)> = spec["bars"]
                .as_array()
                .expect("bars")
                .iter()
                .map(|row| {
                    let px = |i: usize| Fixed::new(num(&row[i]) as i64, 0).expect("won");
                    let day = NaiveDate::parse_from_str(row[0].as_str().expect("day"), "%Y%m%d")
                        .expect("day");
                    let bar = Bar::new(0, px(1), px(2), px(3), px(4), num(&row[5]) as i64)
                        .expect("valid bar");
                    (day, bar)
                })
                .collect();
            accumulator.add(code, &bars).expect("add");
            let Some((_, last)) = bars.iter().rev().find(|(day, _)| *day == anchor) else {
                continue;
            };
            built.with_anchor += 1;
            let official = num(&spec["official_cap"]);
            let cap = if official.is_finite() && official > 0.0 {
                official
            } else {
                num(&spec["cap_100m"]) * 1e8
            };
            members.push(BreadthMember {
                open: last.open().raw() as f64,
                close: last.close().raw() as f64,
                market_cap: cap,
            });
            caps.push(cap);
        }
        built
            .boards
            .insert(board.to_string(), accumulator.snapshot());
        built
            .hhi
            .insert(board.to_string(), concentration_hhi(&caps));
    }
    built.snapshot = compute_market_breadth(&members, &MarketBreadthParams::default());
    built
}

#[test]
fn composition_matches_build_breadth_from_cache() {
    let doc = fixture();
    let case = &doc["build"];
    let expected = &case["expected"];
    let built = compose(case);
    assert_eq!(snapshot_json(built.snapshot), expected["snapshot"]);
    for (board, snapshot) in &built.boards {
        let snapshot = snapshot.as_ref().expect("enough members");
        assert_eq!(
            flat_json(snapshot),
            expected["boards"][board],
            "board {board}"
        );
    }
    assert_eq!(json!(built.hhi), expected["hhi"]);
    assert_eq!(
        json!(built.with_anchor),
        expected["symbols_with_anchor_bar"]
    );
    assert_eq!(json!(built.scanned), expected["symbols_scanned"]);
}

#[test]
fn a_split_symbol_stays_on_the_tape() {
    let doc = fixture();
    let case = &doc["build_split"];
    let expected = &case["expected"];
    let built = compose(case);
    // KOSDAQ has no split: identical.
    let kosdaq = built.boards["KOSDAQ"].as_ref().expect("kosdaq");
    assert_eq!(flat_json(kosdaq), expected["boards"]["KOSDAQ"]);
    // KOSPI: the JSON reader dropped 019900 whole; the kernel keeps it (its windows start after
    // the split, so no axis is dirty).
    let kospi = flat_json(built.boards["KOSPI"].as_ref().expect("kospi"));
    let old = &expected["boards"]["KOSPI"];
    assert_eq!(
        kospi["member_count"].as_u64().expect("n"),
        old["member_count"].as_u64().expect("n") + 1
    );
    assert_eq!(
        kospi["absent_at_session"].as_u64().expect("n") + 1,
        old["absent_at_session"].as_u64().expect("n")
    );
    assert_eq!(kospi["corporate_action_suspect"], json!(0));
    assert_eq!(
        built.with_anchor,
        expected["symbols_with_anchor_bar"].as_u64().expect("n") as usize + 1
    );
}
