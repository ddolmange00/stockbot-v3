//! Rule parity with the Python modules: `fixtures/parity_golden.json` is the output of
//! `stockbot/analysis/metric_evaluations.py` (`evaluate`) and
//! `stockbot/analysis/build_company_analysis.py` (`compute_piotroski_snapshot`) on synthetic
//! inputs (`fixtures/gen_parity_golden.py`). Every number must match bit for bit — percentile
//! rounding (Python `round(x, 1)`), medians, ranks — and every reason string exactly.

use serde_json::Value;
use stock_analysis::evaluate::{self, METRICS, Observation, Peer, SectorIndex};
use stock_analysis::piotroski::{self, PeriodInput};

fn golden() -> Value {
    let text = include_str!("fixtures/parity_golden.json");
    serde_json::from_str(text).expect("golden parses")
}

fn opt_str(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn opt_f64(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn observation(v: &Value) -> Observation {
    Observation {
        value: opt_f64(&v["value"]),
        reason: opt_str(&v["reason"]),
        as_of: opt_str(&v["as_of"]),
        period: opt_str(&v["period"]),
        unit: opt_str(&v["unit"]),
    }
}

#[test]
fn rule_version_is_the_python_modules() {
    assert_eq!(
        golden()["rule_version"].as_str(),
        Some(evaluate::RULE_VERSION)
    );
}

#[test]
fn round1_is_pythons_round() {
    // Exact binary ties round half to even, like CPython's correctly rounded `round`.
    for (x, want) in [
        (62.25, 62.2),
        (6.25, 6.2),
        (37.5, 37.5),
        (0.05, 0.1),
        (2.675, 2.7),
        (12.35, 12.3),
    ] {
        assert_eq!(evaluate::round1(x), want, "round1({x})");
    }
}

#[test]
fn metric_evaluations_match_python() {
    let doc = golden();
    let cases = doc["metric_evaluations"].as_array().expect("cases");
    let peers: Vec<Peer> = cases
        .iter()
        .map(|c| Peer {
            symbol: c["symbol"].as_str().unwrap_or_default().to_string(),
            sector: opt_str(&c["sector"]),
            pit_cutoff: opt_str(&c["pit_cutoff"]),
            observations: METRICS
                .iter()
                .map(|m| observation(&c["observations"][m.key]))
                .collect(),
        })
        .collect();
    let index = SectorIndex::new(&peers);
    let mut ready = 0usize;
    for (case, peer) in cases.iter().zip(&peers) {
        let histories: Vec<Vec<(String, f64)>> = METRICS
            .iter()
            .map(|m| {
                case["histories"][m.key]
                    .as_array()
                    .map(|rows| {
                        rows.iter()
                            .map(|r| {
                                (
                                    r[0].as_str().unwrap_or_default().to_string(),
                                    r[1].as_f64().unwrap_or(f64::NAN),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let got = evaluate::evaluate(peer, &histories, &peers, &index);
        let want = &case["expected"];
        let sym = &peer.symbol;
        assert_eq!(got.as_of.as_deref(), want["as_of"].as_str(), "{sym} as_of");
        assert_eq!(
            Some(got.universe_count as u64),
            want["universe"]["count"].as_u64(),
            "{sym} count"
        );
        let metrics = want["metrics"].as_array().expect("metrics");
        assert_eq!(metrics.len(), got.metrics.len());
        for (g, w) in got.metrics.iter().zip(metrics) {
            let at = format!("{sym}.{}", g.metric);
            assert_eq!(Some(g.metric), w["metric"].as_str(), "{at}");
            assert_eq!(g.unit.as_deref(), w["unit"].as_str(), "{at} unit");
            assert_eq!(
                Some(g.direction.code()),
                w["direction"].as_str(),
                "{at} direction"
            );
            assert_eq!(g.value, w["value"].as_f64(), "{at} value");
            assert_eq!(g.period.as_deref(), w["period"].as_str(), "{at} period");
            assert_eq!(g.as_of.as_deref(), w["as_of"].as_str(), "{at} as_of");
            assert_eq!(Some(g.status), w["status"].as_str(), "{at} status");
            assert_eq!(
                g.blank_reason.as_deref(),
                w["blank_reason"].as_str(),
                "{at} blank_reason"
            );
            let (gs, ws) = (&g.sector, &w["sector"]);
            assert_eq!(Some(gs.status), ws["status"].as_str(), "{at} sector.status");
            assert_eq!(
                gs.group.as_deref(),
                ws["group"].as_str(),
                "{at} sector.group"
            );
            assert_eq!(
                gs.sample.map(|v| v as u64),
                ws["sample"].as_u64(),
                "{at} sector.sample"
            );
            assert_eq!(
                gs.percentile,
                ws["percentile"].as_f64(),
                "{at} sector.percentile"
            );
            assert_eq!(
                gs.rank_high.map(|v| v as u64),
                ws["rank_high"].as_u64(),
                "{at} sector.rank_high"
            );
            assert_eq!(gs.median, ws["median"].as_f64(), "{at} sector.median");
            assert_eq!(gs.position, ws["position"].as_str(), "{at} sector.position");
            assert_eq!(gs.verdict, ws["verdict"].as_str(), "{at} sector.verdict");
            assert_eq!(
                gs.peer_as_of_min.as_deref(),
                ws["peer_as_of_min"].as_str(),
                "{at} sector.peer_as_of_min"
            );
            assert_eq!(
                gs.peer_as_of_max.as_deref(),
                ws["peer_as_of_max"].as_str(),
                "{at} sector.peer_as_of_max"
            );
            assert_eq!(
                gs.blank_reason.as_deref(),
                ws["blank_reason"].as_str(),
                "{at} sector.blank_reason"
            );
            let (gh, wh) = (&g.self_history, &w["self_history"]);
            assert_eq!(Some(gh.status), wh["status"].as_str(), "{at} self.status");
            assert_eq!(
                gh.sample.map(|v| v as u64),
                wh["sample"].as_u64(),
                "{at} self.sample"
            );
            let periods: Vec<String> = wh["periods"]
                .as_array()
                .map(|a| a.iter().filter_map(opt_str).collect())
                .unwrap_or_default();
            assert_eq!(gh.periods, periods, "{at} self.periods");
            let values: Vec<f64> = wh["values"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            assert_eq!(gh.values, values, "{at} self.values");
            assert_eq!(
                gh.percentile,
                wh["percentile"].as_f64(),
                "{at} self.percentile"
            );
            assert_eq!(gh.position, wh["position"].as_str(), "{at} self.position");
            assert_eq!(gh.verdict, wh["verdict"].as_str(), "{at} self.verdict");
            assert_eq!(
                gh.blank_reason.as_deref(),
                wh["blank_reason"].as_str(),
                "{at} self.blank_reason"
            );
            ready += usize::from(gs.status == "READY") + usize::from(gh.status == "READY");
        }
    }
    // The golden exercises both outcomes, not only the NOT_READY paths.
    assert!(ready > 100, "only {ready} READY blocks in the golden");
}

#[test]
fn piotroski_matches_python() {
    let doc = golden();
    let cases = doc["piotroski"].as_array().expect("cases");
    let mut scored = 0usize;
    for (i, case) in cases.iter().enumerate() {
        let periods: Vec<PeriodInput> = case["periods"]
            .as_array()
            .expect("periods")
            .iter()
            .map(|p| PeriodInput {
                period: p["period"].as_str().unwrap_or_default().to_string(),
                fiscal_year: i32::try_from(p["fiscal_year"].as_i64().unwrap_or(0)).unwrap_or(0),
                scope: p["scope"].as_str().unwrap_or_default().to_string(),
                currency: p["currency"].as_str().unwrap_or_default().to_string(),
                unit: p["unit"].as_i64().unwrap_or(0),
                net_income: p["net_income"].as_f64(),
                operating_profit: p["operating_profit"].as_f64(),
                cfo: p["cfo"].as_f64(),
                roa_pct: p["roa_pct"].as_f64(),
                debt_ratio: p["debt_ratio"].as_f64(),
                current_ratio: p["current_ratio"].as_f64(),
                capital_stock: p["capital_stock"].as_f64(),
                gross_margin: p["gross_margin"].as_f64(),
                reported_flows: None,
                sales: p["sales"].as_f64(),
                total_assets: p["total_assets"].as_f64(),
                source_revision: p["source_revision"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            })
            .collect();
        match (piotroski::score(&periods), &case["expected"]) {
            (Ok(score), want) if !want.is_null() => {
                scored += 1;
                assert_eq!(
                    Some(i64::from(score.f_score)),
                    want["f_score"].as_i64(),
                    "case {i} f_score"
                );
                assert_eq!(
                    Some(i64::from(score.coverage)),
                    want["coverage"].as_i64(),
                    "case {i} coverage"
                );
                assert_eq!(
                    Some(score.current_period.as_str()),
                    want["current_period"].as_str(),
                    "case {i}"
                );
                assert_eq!(
                    Some(score.prior_period.as_str()),
                    want["prior_period"].as_str(),
                    "case {i}"
                );
                assert_eq!(
                    Some(score.cfo_proxy_used),
                    want["cfo_proxy_used"].as_bool(),
                    "case {i} proxy"
                );
                assert_eq!(
                    Some(score.fundamentals_revision.as_str()),
                    want["fundamentals_revision"].as_str(),
                    "case {i} revision"
                );
                let components: Vec<(String, bool)> = want["components"]
                    .as_array()
                    .expect("components")
                    .iter()
                    .map(|c| {
                        (
                            c[0].as_str().unwrap_or_default().to_string(),
                            c[1].as_bool().unwrap_or(false),
                        )
                    })
                    .collect();
                let got: Vec<(String, bool)> = stock_lake::analysis_schema::PIOTROSKI_CRITERIA
                    .iter()
                    .zip(score.criteria)
                    .map(|(name, c)| ((*name).to_string(), c.unwrap_or(false)))
                    .collect();
                assert_eq!(got, components, "case {i} components");
                let missing: Vec<&str> = want["missing"]
                    .as_array()
                    .expect("missing")
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                assert_eq!(piotroski::missing(&score), missing, "case {i} missing");
            }
            (Err(code), want) if want.is_null() => {
                assert_eq!(
                    Some(code),
                    case["blank_reason"].as_str(),
                    "case {i} blank reason"
                );
            }
            (got, want) => panic!("case {i}: rust {got:?} vs python {want}"),
        }
    }
    // Gate refusals are matched too; this only keeps the golden from being all refusals.
    assert!(scored >= 50, "only {scored} scored cases");
}
