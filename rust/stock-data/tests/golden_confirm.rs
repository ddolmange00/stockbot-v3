//! Golden (STR-32 WP3): `stock_data::confirm` on real session bars — the 2026-10-12 KR regular
//! session of six names rolled into M5, and the verdicts of an independent oracle written from the
//! module's rule table (`fixtures/gen_confirm_parity.py`, integers only). 1,214 cases: every kernel
//! and every answer it can give (`tally` in the fixture), so a kernel that drifts from its table
//! fails here on real prices, not only on the unit tests' crafted bars.

use serde::Deserialize;
use std::collections::BTreeMap;
use stock_data::bar::Bar;
use stock_data::confirm::{
    CONFIRM_RULE, Decision, Unknown, failed_breakout, higher_low, reclaim, retest_hold,
    volume_climax,
};
use stock_domain::numeric::Price;

const FIXTURE: &str = include_str!("fixtures/confirm_parity.json");

#[derive(Deserialize)]
struct Golden {
    lanes: BTreeMap<String, Vec<[i64; 6]>>,
    cases: Vec<Case>,
    tally: BTreeMap<String, usize>,
}

#[derive(Deserialize)]
struct Case {
    lane: String,
    from: usize,
    len: usize,
    kernel: String,
    level: Option<i64>,
    buffer_bp: Option<u32>,
    touch_bp: Option<u32>,
    breakout_low: Option<i64>,
    at: Option<usize>,
    rank: Option<usize>,
    min_bars: Option<usize>,
    expect: Vec<serde_json::Value>,
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("a price")
}

fn lane(rows: &[[i64; 6]]) -> Vec<Bar> {
    rows.iter()
        .map(|&[ts, o, h, l, c, v]| {
            Bar::new(ts, price(o), price(h), price(l), price(c), v).expect("a session bar")
        })
        .collect()
}

/// The oracle's answer as a [`Decision`] (`index` within the slice; `at_ns` from the slice).
fn expected(case: &Case, slice: &[Bar]) -> Decision {
    let index = || case.expect[1].as_u64().expect("an index") as usize;
    let verdict = || stock_data::confirm::Verdict {
        at_ns: slice[index()].ts_ns(),
        index: index(),
    };
    match case.expect[0].as_str().expect("a kind") {
        "C" => Decision::Confirmed(verdict()),
        "I" => Decision::Invalidated(verdict()),
        "N" => Decision::NotYet,
        "U" => match case.expect[1].as_str() {
            Some("NoBars") => Decision::Unknown(Unknown::NoBars),
            Some("TooFewBars") => Decision::Unknown(Unknown::TooFewBars {
                need: case.expect[2].as_u64().expect("need") as usize,
                have: case.expect[3].as_u64().expect("have") as usize,
            }),
            other => panic!("an unknown reason {other:?}"),
        },
        other => panic!("a kind {other}"),
    }
}

#[test]
fn the_kernels_give_the_oracles_verdicts_on_the_real_session() {
    assert_eq!(CONFIRM_RULE, "confirm.2026-10-13.2");
    let golden: Golden = serde_json::from_str(FIXTURE).expect("the fixture");
    let lanes: BTreeMap<&str, Vec<Bar>> = golden
        .lanes
        .iter()
        .map(|(name, rows)| (name.as_str(), lane(rows)))
        .collect();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for case in &golden.cases {
        let bars = &lanes[case.lane.as_str()];
        let slice = &bars[case.from..case.from + case.len];
        let level = || price(case.level.expect("a level"));
        let got = match case.kernel.as_str() {
            "reclaim" => reclaim(slice, level(), case.buffer_bp.expect("b")),
            "higher_low" => higher_low(slice),
            "failed_breakout" => failed_breakout(
                slice,
                level(),
                case.buffer_bp.expect("b"),
                price(case.breakout_low.expect("the breakout bar's low")),
            ),
            "retest_hold" => retest_hold(
                slice,
                level(),
                case.touch_bp.expect("touch"),
                case.buffer_bp.expect("b"),
            ),
            "volume_climax" => volume_climax(
                slice,
                case.at.expect("at"),
                case.rank.expect("rank"),
                case.min_bars.expect("min_bars"),
            ),
            other => panic!("a kernel {other}"),
        }
        .expect("a well-formed case");
        assert_eq!(
            got,
            expected(case, slice),
            "{} {} from {} ({:?})",
            case.kernel,
            case.lane,
            case.from,
            case.expect
        );
        let kind = case.expect[0].as_str().expect("a kind");
        *seen.entry(format!("{}:{kind}", case.kernel)).or_default() += 1;
    }
    assert_eq!(seen, golden.tally, "every case was run");
    for kernel in [
        "reclaim:C",
        "reclaim:I",
        "failed_breakout:C",
        "retest_hold:C",
        "retest_hold:I",
        "higher_low:C",
        "volume_climax:C",
        "volume_climax:U",
    ] {
        assert!(
            golden.tally.get(kernel).is_some_and(|n| *n > 0),
            "{kernel} occurs"
        );
    }
}
