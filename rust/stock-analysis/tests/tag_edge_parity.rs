//! Parity of `stock_analysis::tag_edge` and its kernels with the legacy Python measurement on
//! `fixtures/tag_edge_parity.json` (`fixtures/gen_tag_edge_parity.py`, which called the Python
//! originals): the binomial tail, BH/BHY, the exact stratified test, the KR measurement cost,
//! each candidate's hit / miss / unknown and both report layers. Every number is compared bit for
//! bit — the kernels follow the Python operation order and CPython's own `lgamma`.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;
use stock_analysis::tag_edge::{
    CostBasis, DayBar, KrMeasurementCost, Observation, Pair, Session, Tape, edge_report, judge,
    resolve_turnover, verdict_report,
};
use stock_data::quant::multiple_testing::{bh_qvalues, bhy_qvalues, binomial_sf_ge};
use stock_data::quant::stratified::stratified_2x2_test;

fn golden() -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/tag_edge_parity.json"
    ))
    .expect("fixture");
    serde_json::from_str(&text).expect("json")
}

fn f(v: &Value) -> Option<f64> {
    match v {
        Value::Null => None,
        Value::String(s) if s == "nan" => Some(f64::NAN),
        other => Some(other.as_f64().expect("number")),
    }
}

fn same(a: Option<f64>, b: Option<f64>, what: &str) {
    match (a, b) {
        (None, None) => {}
        (Some(x), Some(y)) => assert!(
            x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()),
            "{what}: rust {x:?} != python {y:?}"
        ),
        _ => panic!("{what}: rust {a:?} != python {b:?}"),
    }
}

#[test]
fn binomial_tail_is_the_python_double() {
    let g = golden();
    for case in g["binomial"].as_array().unwrap() {
        let k = case["k"].as_i64().unwrap();
        let n = case["n"].as_i64().unwrap();
        let p = case["p"].as_f64().unwrap();
        let sf = binomial_sf_ge(k, n, p).unwrap();
        same(Some(sf), f(&case["sf"]), &format!("binomial({k},{n},{p})"));
    }
}

#[test]
fn bh_and_bhy_are_the_python_doubles() {
    let g = golden();
    for case in g["fdr"].as_array().unwrap() {
        let p: Vec<f64> = case["p"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        for (name, got) in [
            ("bh", bh_qvalues(&p).unwrap()),
            ("bhy", bhy_qvalues(&p).unwrap()),
        ] {
            let want: Vec<f64> = case[name]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            assert_eq!(got.len(), want.len());
            for (i, (a, b)) in got.iter().zip(&want).enumerate() {
                same(Some(*a), Some(*b), &format!("{name}{p:?}[{i}]"));
            }
        }
    }
}

#[test]
fn the_stratified_test_is_the_python_result() {
    let g = golden();
    for case in g["stratified"].as_array().unwrap() {
        let strata: Vec<(u64, u64, u64, u64)> = case["strata"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                let c: Vec<u64> = s
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_u64().unwrap())
                    .collect();
                (c[0], c[1], c[2], c[3])
            })
            .collect();
        let floor = case["min_informative_strata"].as_u64().unwrap() as usize;
        let got = stratified_2x2_test(&strata, floor);
        let want = &case["result"];
        let what = format!("{strata:?}");
        for (key, value) in [
            ("n_strata", got.n_strata as u64),
            ("n_informative", got.n_informative as u64),
            ("n_dropped_no_treatment", got.n_dropped_no_treatment as u64),
            ("n_dropped_no_control", got.n_dropped_no_control as u64),
            (
                "n_dropped_zero_variance",
                got.n_dropped_zero_variance as u64,
            ),
            ("treat_hits", got.treat_hits),
            ("treat_n", got.treat_n),
            ("control_hits", got.control_hits),
            ("control_n", got.control_n),
        ] {
            assert_eq!(value, want[key].as_u64().unwrap(), "{what} {key}");
        }
        same(
            got.pooled_treat_rate,
            f(&want["pooled_treat_rate"]),
            &format!("{what} pooled_treat"),
        );
        same(
            got.pooled_control_rate,
            f(&want["pooled_control_rate"]),
            &format!("{what} pooled_ctrl"),
        );
        same(
            got.risk_diff_mh,
            f(&want["risk_diff_mh"]),
            &format!("{what} rd"),
        );
        same(
            got.odds_ratio_mh,
            f(&want["odds_ratio_mh"]),
            &format!("{what} or"),
        );
        same(got.p_value, f(&want["p_value"]), &format!("{what} p"));
    }
}

#[test]
fn the_kr_measurement_cost_is_the_legacy_round_trip() {
    let g = golden();
    let rt = &g["round_trip"];
    let cost = KrMeasurementCost::legacy();
    same(
        Some(cost.flat_round_trip_pct),
        f(&rt["default_round_trip_pct"]),
        "DEFAULT_ROUND_TRIP_PCT",
    );
    for row in rt["rows"].as_array().unwrap() {
        let turnover = f(&row["turnover"]);
        same(
            Some(cost.round_trip_for(turnover).unwrap()),
            f(&row["pct"]),
            &format!("round_trip_for({turnover:?})"),
        );
    }
    for row in rt["resolve"].as_array().unwrap() {
        let got = resolve_turnover(
            f(&row["official"]),
            f(&row["close"]).unwrap(),
            row["volume"].as_f64().unwrap(),
        );
        same(got, f(&row["turnover"]), &format!("resolve {row}"));
    }
}

const NS: i64 = 1_000_000_000;

/// 09:00 KST of `YYYYMMDD` (UTC midnight) as `(Date32, open_ns)`.
fn session_of(date: &str) -> Session {
    let d = chrono::NaiveDate::parse_from_str(date, "%Y%m%d").unwrap();
    let day = (d - chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()).num_days() as i32;
    Session {
        day,
        open_ns: i64::from(day) * 86_400 * NS,
    }
}

fn bar_of(row: &Value) -> DayBar {
    let close = row["close"].as_f64().unwrap();
    DayBar {
        open: row["open"].as_f64().unwrap(),
        high: f(&row["high"]).unwrap_or(f64::NAN),
        low: row["low"].as_f64().unwrap(),
        close,
        volume: row["volume"].as_f64().unwrap(),
        turnover: f(&row["turnover_krw"]),
        close_raw: close as i64,
        scale: 0,
    }
}

#[test]
fn every_candidate_and_both_layers_are_the_legacy_verdicts() {
    let g = golden();
    let v = &g["verdict"];
    let sessions: Vec<Session> = v["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| session_of(d.as_str().unwrap()))
        .collect();
    let by_date: HashMap<String, Session> = v["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d.as_str().unwrap().to_string(),
                session_of(d.as_str().unwrap()),
            )
        })
        .collect();
    let filler = bar_of(&v["fillers"]["row"]);
    let fillers = v["fillers"]["count"].as_u64().unwrap();
    let mut bars: HashMap<String, BTreeMap<i32, DayBar>> = HashMap::new();
    for (date, rows) in v["snapshots"].as_object().unwrap() {
        let day = by_date[date].day;
        for j in 0..fillers {
            bars.entry(format!("F{j:03}"))
                .or_default()
                .insert(day, filler);
        }
        for (sym, row) in rows.as_object().unwrap() {
            bars.entry(sym.clone())
                .or_default()
                .insert(day, bar_of(row));
        }
    }
    let tape = Tape {
        sessions,
        bars,
        ..Tape::default()
    };
    let cost = CostBasis::Kr(KrMeasurementCost::legacy());
    let records = v["records"].as_array().unwrap();
    let outcomes = v["outcomes"].as_array().unwrap();
    let mut observations = Vec::new();
    for (i, rec) in records.iter().enumerate() {
        let forward = &by_date[rec["forward_date"].as_str().unwrap()];
        // A premarket scan of the forward session (08:00 KST), as the legacy cohort was.
        let obs = Observation {
            candidate_id: format!("c{i}"),
            instrument_id: rec["symbol"].as_str().unwrap().to_string(),
            strategy_id: "S".into(),
            decided_at_ns: forward.open_ns - 3_600 * NS,
            anchor_ns: forward.open_ns - 3_600 * NS,
            tags: rec["tags"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_str().unwrap().to_string())
                .collect(),
        };
        let judged = judge(&obs, &tape, &cost, true).unwrap();
        assert_eq!(
            judged.forward_day,
            Some(forward.day),
            "record {i} forward session"
        );
        assert_eq!(
            judged.outcome.hit(),
            outcomes[i].as_bool(),
            "record {i} {rec}: rust {judged:?}"
        );
        observations.push((obs, judged));
    }
    let pairs: Vec<Pair<'_>> = observations
        .iter()
        .map(|(obs, judged)| Pair {
            instrument_id: &obs.instrument_id,
            forward_day: judged.forward_day.unwrap(),
            tags: &obs.tags,
            undecided: &[],
            hit: judged.outcome.hit(),
        })
        .collect();

    // VERDICT = build_tag_report.
    let report = verdict_report(&pairs).unwrap();
    let want = &v["tag_report"];
    assert_eq!(
        report.candidate_dates as u64,
        want["candidate_dates"].as_u64().unwrap()
    );
    assert_eq!(
        report.total_candidates as u64,
        want["total_candidates"].as_u64().unwrap()
    );
    assert_eq!(report.known as u64, want["known"].as_u64().unwrap());
    assert_eq!(report.unknown as u64, want["unknown"].as_u64().unwrap());
    assert_eq!(report.overall_hits, want["overall_hits"].as_u64().unwrap());
    same(
        report.overall_hit_rate,
        f(&want["overall_hit_rate"]),
        "overall_hit_rate",
    );
    let rows = want["per_tag"].as_array().unwrap();
    assert_eq!(report.per_tag.len(), rows.len());
    for (got, row) in report.per_tag.iter().zip(rows) {
        let tag = row["tag"].as_str().unwrap();
        assert_eq!(got.tag, tag, "verdict order");
        assert_eq!(got.n, row["n"].as_u64().unwrap(), "{tag} n");
        assert_eq!(got.hits, row["hits"].as_u64().unwrap(), "{tag} hits");
        same(
            Some(got.hit_rate),
            f(&row["hit_rate"]),
            &format!("{tag} hit_rate"),
        );
        same(got.lift, f(&row["lift"]), &format!("{tag} lift"));
        same(got.p_value, f(&row["p_value"]), &format!("{tag} p"));
        same(got.q_value, f(&row["q_value"]), &format!("{tag} q"));
        assert_eq!(
            got.significant,
            row["significant"].as_bool().unwrap(),
            "{tag} significant"
        );
    }

    // STRATIFIED = measure_tag_edges over the fixture's tag list.
    let registry: Vec<String> = v["edge_registry"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_string())
        .collect();
    let reg: Vec<(&str, &str)> = registry.iter().map(|t| (t.as_str(), "x")).collect();
    let edges = edge_report(&pairs, &reg).unwrap();
    let want = &v["tag_edges"];
    assert_eq!(edges.label, want["label"].as_str().unwrap());
    assert_eq!(edges.n_tags as u64, want["n_tags"].as_u64().unwrap());
    assert_eq!(
        edges.n_tags_in_fdr_family as u64,
        want["n_tags_in_fdr_family"].as_u64().unwrap()
    );
    assert_eq!(
        edges.n_significant as u64,
        want["n_significant"].as_u64().unwrap()
    );
    let rows = want["rows"].as_array().unwrap();
    assert_eq!(edges.rows.len(), rows.len());
    for (got, row) in edges.rows.iter().zip(rows) {
        let tag = row["tag"].as_str().unwrap();
        assert_eq!(got.tag, tag, "edge order");
        for (key, value) in [
            ("n_days", got.n_days as u64),
            ("n_informative", got.n_informative as u64),
            ("treat_n", got.treat_n),
            ("treat_hits", got.treat_hits),
            ("control_n", got.control_n),
            ("control_hits", got.control_hits),
        ] {
            assert_eq!(value, row[key].as_u64().unwrap(), "{tag} {key}");
        }
        same(
            got.pooled_treat_rate,
            f(&row["pooled_treat_rate"]),
            &format!("{tag} ptr"),
        );
        same(
            got.pooled_control_rate,
            f(&row["pooled_control_rate"]),
            &format!("{tag} pcr"),
        );
        same(got.edge, f(&row["edge"]), &format!("{tag} edge"));
        same(
            got.odds_ratio_mh,
            f(&row["odds_ratio_mh"]),
            &format!("{tag} or"),
        );
        same(got.p_value, f(&row["p_value"]), &format!("{tag} p"));
        same(got.q_value, f(&row["q_value"]), &format!("{tag} q"));
        assert_eq!(
            got.significant,
            row["significant"].as_bool().unwrap(),
            "{tag} sig"
        );
        assert_eq!(
            got.all_days_zero_treatment,
            row["all_days_zero_treatment"].as_bool().unwrap(),
            "{tag} zero"
        );
    }
}
