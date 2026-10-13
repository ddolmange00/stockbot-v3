//! Golden: the level engine's bands on real charts in both width modes
//! (STR-32 §6-1, lead 46 2026-10-13) — the review sample for moving
//! `STRUCTURE.CONFLUENCE` from [`BandWidth::SINGLE`] to [`BandWidth::PER_TF`].
//!
//! `tests/fixtures/level_engine_real.json` (af, `gen_level_engine_real.py`
//! beside it, read-only from the canonical lake on 2026-10-13): five names
//! (KR 005930, 000660, 247540; US AAPL, TSLA), each the last 280 completed
//! daily bars, the completed weeks before the last day's week rolled from
//! them, and the hourly bars of the last 15 sessions rolled from the lake's
//! regular-session minutes. For each name and mode the golden holds the bands
//! around the last daily close (the daily evidence, as `derive.rs` folds it)
//! and around the last hour's close (the daily evidence plus the hourly zones,
//! the refold). Written with `STOCK_DATA_UPDATE_GOLDEN=1 cargo test -p
//! stock-data --test golden_level_engine_real`, then read by a person: the
//! diff between the modes is the review, not a value worked by hand.

use std::path::PathBuf;

use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::indicators::wilder_atr;
use stock_data::structure::level_engine::{
    Band, BandSet, BandWidth, Evidence, build_bands, daily_evidence, tf_zone_evidence,
};
use stock_data::structure::swings::PivotTimeframe;
use stock_data::tick::tick_size;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};

fn fixture() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/level_engine_real.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

fn bars(rows: &Value, scale: u8) -> Vec<Bar> {
    let price =
        |v: &Value| -> Price { Fixed::new(v.as_i64().expect("raw"), scale).expect("price") };
    rows.as_array()
        .expect("rows")
        .iter()
        .map(|r| {
            Bar::new(
                r[0].as_i64().expect("ts"),
                price(&r[1]),
                price(&r[2]),
                price(&r[3]),
                price(&r[4]),
                r[5].as_i64().expect("volume"),
            )
            .expect("bar")
        })
        .collect()
}

fn band(b: &Band) -> Value {
    let kinds: Vec<&str> = b.evidence.iter().map(|e| e.kind.code()).collect();
    let labels: Vec<&str> = b.evidence.iter().map(|e| e.label.as_str()).collect();
    let tfs: Vec<&str> = b.tfs.iter().map(|tf| tf.code()).collect();
    json!({
        "lo": b.lo.raw(),
        "hi": b.hi.raw(),
        "strength": (b.strength * 1000.0).round_ties_even() / 1000.0,
        "state": b.state.code(),
        "tfs": tfs.join("+"),
        "kinds": kinds.join("+"),
        "evidence": labels,
    })
}

fn set(s: &BandSet) -> Value {
    json!({
        "anchor": s.price.raw(),
        "supports_nearest": s.supports_nearest().into_iter().map(band).collect::<Vec<_>>(),
        "resistances_nearest": s.resistances_nearest().into_iter().map(band).collect::<Vec<_>>(),
        "inside": s.inside.iter().map(band).collect::<Vec<_>>(),
    })
}

fn modes(
    market: MarketId,
    anchor: Price,
    evidence: &[Evidence],
    atr: stock_data::indicators::AtrValue,
) -> Value {
    let tick = tick_size(market, anchor).expect("tick");
    let mut out = serde_json::Map::new();
    for width in [BandWidth::SINGLE, BandWidth::PER_TF] {
        let bands = build_bands(anchor, atr, tick, evidence, width).expect("bands");
        out.insert(width.code().to_owned(), set(&bands));
    }
    Value::Object(out)
}

fn golden() -> Value {
    let fixture = fixture();
    let mut out = serde_json::Map::new();
    for name in fixture["names"].as_array().expect("names") {
        let ticker = name["ticker"].as_str().expect("ticker");
        let market = match name["market"].as_str().expect("market") {
            "KR" => MarketId::Kr,
            "US" => MarketId::Us,
            other => panic!("market {other}"),
        };
        let scale = u8::try_from(name["price_scale"].as_u64().expect("scale")).expect("u8");
        let d1 = bars(&name["d1"], scale);
        let w1 = bars(&name["w1"], scale);
        let h1 = bars(&name["h1"], scale);
        let atr = wilder_atr(&d1, 14).expect("kernel").expect("warm");
        let daily = daily_evidence(market, &d1, &w1, atr).expect("daily evidence");
        let close = d1.last().expect("a day").close();
        let hourly = tf_zone_evidence(PivotTimeframe::H1, &h1).expect("hourly zones");
        let refold: Vec<Evidence> = daily.iter().chain(&hourly).cloned().collect();
        let hour_close = h1.last().expect("an hour").close();
        out.insert(
            ticker.to_owned(),
            json!({
                "market": market.code(),
                "price_scale": scale,
                "d1_atr": (atr.stat() * 1000.0).round_ties_even() / 1000.0,
                "daily_evidence_n": daily.len(),
                "hourly_zone_n": hourly.len(),
                "day": modes(market, close, &daily, atr),
                "hour": modes(market, hour_close, &refold, atr),
            }),
        );
    }
    Value::Object(out)
}

/// On every real chart, anchor and width mode the bands are disjoint (lead 6e 2026-10-14, the
/// review of this golden): no two overlap or nest, on one side or across — no "resistance"
/// reaches into the band holding the price — and at most one band holds the price.
#[test]
fn real_chart_bands_never_overlap_nest_or_reach_into_the_price_band() {
    let got = golden();
    for (ticker, name) in got.as_object().expect("names") {
        for frame in ["day", "hour"] {
            for mode in ["SINGLE", "PER_TF"] {
                let set = &name[frame][mode];
                let anchor = set["anchor"].as_i64().expect("anchor");
                let mut edges: Vec<(i64, i64)> =
                    ["supports_nearest", "resistances_nearest", "inside"]
                        .into_iter()
                        .flat_map(|side| set[side].as_array().expect("bands").iter())
                        .map(|b| (b["lo"].as_i64().expect("lo"), b["hi"].as_i64().expect("hi")))
                        .collect();
                edges.sort_unstable();
                for pair in edges.windows(2) {
                    assert!(
                        pair[0].1 < pair[1].0,
                        "{ticker} {frame} {mode}: {:?} and {:?} overlap",
                        pair[0],
                        pair[1]
                    );
                }
                let inside = set["inside"].as_array().expect("inside");
                assert!(inside.len() <= 1, "{ticker} {frame} {mode}: {inside:?}");
                for band in inside {
                    let (lo, hi) = (band["lo"].as_i64(), band["hi"].as_i64());
                    assert!(
                        lo <= Some(anchor) && Some(anchor) <= hi,
                        "{ticker} {frame} {mode}"
                    );
                }
            }
        }
    }
}

#[test]
fn real_chart_bands_in_both_width_modes_are_the_reviewed_ones() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/level_engine_real_golden.json");
    let got = golden();
    if std::env::var_os("STOCK_DATA_UPDATE_GOLDEN").is_some() {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&got).expect("json") + "\n",
        )
        .expect("write golden");
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_DATA_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let want: Value = serde_json::from_str(&text).expect("json");
    assert_eq!(got, want);
}
