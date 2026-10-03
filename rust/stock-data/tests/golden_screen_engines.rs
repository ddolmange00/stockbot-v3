//! Golden (STR-25 S5): the legacy daily engine layer — `stock_data::screen::engines`
//! with the pattern ports under `screen::patterns`, the context tags of
//! `screen::context`, the level confluence and the scan bar's candidate types
//! of `screen::confluence`.
//!
//! `fixtures/screen_engines_parity.json`, written by
//! `fixtures/gen_screen_engines_parity.py` with the repository venv, holds what
//! the legacy adapters returned (`NOT_EVALUATED` / `EVALUATED_FALSE` / their
//! votes and `support` / `resistance` levels) for 32 engines on seeded
//! regime-switching series (KR whole-won and US four-decimal), judged at
//! hundreds of as-of bars, and what the confluence, the classifier and close
//! strength made of them. Every run, tag and level must match exactly, every
//! float bit for bit.

use serde_json::Value;
use stock_data::bar::Bar;
use stock_data::screen::confluence::{
    ConfluenceZone, ScanBar, candidate_types, level_confluence, level_proximity_score, round2,
};
use stock_data::screen::context::close_strength;
use stock_data::screen::engines::{EngineMarket, EngineRun, run_engines};
use stock_data::screen::pyf::{avg_volume, ohlcv_of, wilder_atr};
use stock_data::screen::trend_state::{TrendState, trend_state};
use stock_domain::numeric::Price;

const FIXTURE: &str = include_str!("fixtures/screen_engines_parity.json");
const DAY_NS: i64 = 86_400_000_000_000;

fn py(value: &Value) -> Option<f64> {
    value
        .as_str()
        .map(|s| s.parse::<f64>().expect("repr float"))
}

fn bars_of(series: &Value) -> Vec<Bar> {
    let scale = u8::try_from(series["scale"].as_u64().expect("scale")).expect("scale");
    series["bars"]
        .as_array()
        .expect("bars")
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let r: Vec<i64> = row
                .as_array()
                .expect("row")
                .iter()
                .map(|v| v.as_i64().expect("int"))
                .collect();
            let p = |raw| Price::new(raw, scale).expect("price");
            Bar::new(i as i64 * DAY_NS, p(r[0]), p(r[1]), p(r[2]), p(r[3]), r[4]).expect("bar")
        })
        .collect()
}

fn zone_matches(expected: &Value, actual: Option<ConfluenceZone>) -> bool {
    match (expected.as_array(), actual) {
        (None, None) => true,
        (Some(z), Some(a)) => {
            py(&z[0]) == Some(a.lo)
                && py(&z[1]) == Some(a.hi)
                && py(&z[2]) == Some(a.center)
                && z[3].as_u64() == Some(a.count as u64)
        }
        _ => false,
    }
}

#[test]
fn the_engine_layer_reproduces_the_legacy_adapters() {
    let doc: Value = serde_json::from_str(FIXTURE).expect("fixture");
    let names: Vec<&str> = doc["engines"]
        .as_array()
        .expect("engines")
        .iter()
        .map(|v| v.as_str().expect("name"))
        .collect();
    let all_bars: Vec<Vec<Bar>> = doc["series"]
        .as_array()
        .expect("series")
        .iter()
        .map(bars_of)
        .collect();
    let mut mismatches: Vec<String> = Vec::new();
    let mut voted = vec![0usize; names.len()];
    let cases = doc["cases"].as_array().expect("cases");
    for case in cases {
        let s = case["series"].as_u64().expect("series") as usize;
        let end = case["end"].as_u64().expect("end") as usize;
        let bars = &all_bars[s][..end];
        let f = ohlcv_of(bars);
        let trend_down = trend_state(bars)
            .expect("trend")
            .map(|t| t == TrendState::Downtrend);
        let got = run_engines(bars, &f, trend_down, EngineMarket::KR).expect("engines");
        assert_eq!(got.engines.len(), names.len());
        let expected = case["engines"].as_array().expect("engine rows");
        for (k, (report, want)) in got.engines.iter().zip(expected).enumerate() {
            assert_eq!(report.engine, names[k]);
            assert_eq!(report.worlds.len(), 1, "KR runs are decided");
            let run = &report.worlds[0];
            let ok = match (want[0].as_str().expect("state"), run) {
                ("NE", EngineRun::NotEvaluated) | ("EF", EngineRun::EvaluatedFalse) => true,
                (
                    "V",
                    EngineRun::Voted {
                        tags,
                        support,
                        resistance,
                    },
                ) => {
                    voted[k] += 1;
                    let want_tags: Vec<&str> = want[1]
                        .as_array()
                        .expect("tags")
                        .iter()
                        .map(|t| t.as_str().expect("tag"))
                        .collect();
                    want_tags == tags.iter().map(String::as_str).collect::<Vec<_>>()
                        && py(&want[2]) == *support
                        && py(&want[3]) == *resistance
                }
                _ => false,
            };
            if !ok {
                mismatches.push(format!(
                    "series {s} end {end} {}: want {want} got {run:?}",
                    names[k]
                ));
            }
        }

        let Some(scan) = case.get("scan") else {
            continue;
        };
        let n = f.len();
        let window = &f[n - 25..];
        let atr = wilder_atr(window, 14).expect("atr");
        let rvol = f[n - 1].volume / avg_volume(&window[..24], 20).expect("avg");
        let bar = ScanBar {
            open: f[n - 1].open,
            high: f[n - 1].high,
            low: f[n - 1].low,
            close: f[n - 1].close,
            prior_high: f[n - 2].high,
            prior_low: f[n - 2].low,
            prior_close: f[n - 2].close,
            atr,
            rvol,
        };
        let types: Vec<&str> = scan["types"]
            .as_array()
            .expect("types")
            .iter()
            .map(|t| t.as_str().expect("type"))
            .collect();
        let supports: Vec<f64> = got
            .engines
            .iter()
            .filter_map(|e| match &e.worlds[0] {
                EngineRun::Voted { support, .. } => *support,
                _ => None,
            })
            .collect();
        let resistances: Vec<f64> = got
            .engines
            .iter()
            .filter_map(|e| match &e.worlds[0] {
                EngineRun::Voted { resistance, .. } => *resistance,
                _ => None,
            })
            .collect();
        let (support_zone, _) = level_confluence(&supports, bar.close, bar.atr);
        let (_, resistance_zone) = level_confluence(&resistances, bar.close, bar.atr);
        let (decided_support, decided_resistance) = got.confluence(bar.close, bar.atr);
        let strength = close_strength(&f[n - 1], atr).map(|(a, b, c)| vec![a, b, c]);
        let want_strength: Option<Vec<bool>> = scan["close_strength"]
            .as_array()
            .map(|v| v.iter().map(|b| b.as_bool().expect("bool")).collect());
        let checks = [
            ("atr", py(&scan["atr"]) == Some(atr)),
            ("rvol", py(&scan["rvol"]) == Some(rvol)),
            (
                "level_proximity",
                py(&scan["level_proximity"]) == Some(round2(level_proximity_score(&bar))),
            ),
            ("types", types == candidate_types(&bar)),
            (
                "support_zone",
                zone_matches(&scan["support_zone"], support_zone),
            ),
            (
                "resistance_zone",
                zone_matches(&scan["resistance_zone"], resistance_zone),
            ),
            ("decided_support", decided_support == Ok(support_zone)),
            (
                "decided_resistance",
                decided_resistance == Ok(resistance_zone),
            ),
            ("close_strength", strength == want_strength),
        ];
        for (what, ok) in checks {
            if !ok {
                mismatches.push(format!("series {s} end {end} scan {what}: want {scan}"));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatches of {} cases:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches[..mismatches.len().min(40)].join("\n")
    );
    // Every engine voted somewhere in the sweep, so no port is pinned only by
    // its refusals.
    let silent: Vec<&str> = names
        .iter()
        .zip(&voted)
        .filter(|(_, n)| **n == 0)
        .map(|(name, _)| *name)
        .collect();
    assert!(silent.is_empty(), "engines never voted: {silent:?}");
}

/// A market without a stated money floor carries both outcomes of a money
/// surge whose other conditions hold, and decides the ones they rule out.
#[test]
fn an_unstated_money_floor_leaves_the_money_surge_open() {
    use stock_data::screen::patterns::daily::{Outcome, detect_volume_money_surge};
    use stock_data::screen::pyf::Ohlcv;
    let mut bars: Vec<Ohlcv> = (0..30)
        .map(|_| Ohlcv {
            open: 100.0,
            high: 101.0,
            low: 99.0,
            close: 100.5,
            volume: 1_000.0,
        })
        .collect();
    bars.push(Ohlcv {
        open: 100.0,
        high: 120.0,
        low: 99.0,
        close: 119.0,
        volume: 9_000.0,
    });
    match detect_volume_money_surge(&bars, None) {
        Some(Outcome::Possible(worlds)) => {
            assert_eq!(worlds.len(), 2);
            assert!(!worlds[0].is_money_surge && worlds[1].is_money_surge);
        }
        other => panic!("expected two worlds, got {other:?}"),
    }
    // A red bar fails whatever the floor.
    let last = bars.len() - 1;
    bars[last].close = 99.5;
    assert!(matches!(
        detect_volume_money_surge(&bars, None),
        Some(Outcome::Decided(r)) if !r.is_money_surge
    ));
}
