//! Golden: the lanes the 2026-10-10 US remaining-break rule must not move
//! (`stock_data::adjust::view`, "Remaining breaks").
//!
//! `fixtures/adjust_unaffected_lanes.json` was written by the kernel **before**
//! that rule (`price-policy.2026-10-04.5`, commit 5c7d1321): KR lanes (a limit
//! breach, a consolidation the ledger explains, a bar of unknown basis) and US
//! lanes no remaining break reaches (a split the ledger explains, ordinary
//! days, a large move inside the ratio band). Their bars, multipliers, cuts and
//! segments must stay identical; only the factor revision moves with the rule
//! version (not compared here). Re-write it only on purpose:
//! `STOCK_DATA_UPDATE_GOLDEN=1 cargo test -p stock-data --test golden_adjust_unaffected`.

use std::path::PathBuf;

use serde_json::{Value, json};
use stock_data::adjust::{
    AdjustedSeries, AsOf, BarBasis, Knowable, PricePolicy, Ratio, RawAction, ReplayMode,
    ResolveConfig, SeriesBar, adjust_series,
};
use stock_data::bar::Bar;
use stock_domain::canonical::{CorporateActionKind, date32_from_iso};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;

const DAY_NS: i64 = 86_400_000_000_000;

fn d(iso: &str) -> i32 {
    date32_from_iso(iso).expect("iso date")
}

fn lane(points: &[(&str, i64, i64)], basis: &[BarBasis]) -> Vec<SeriesBar> {
    points
        .iter()
        .enumerate()
        .map(|(i, (iso, close, volume))| {
            let p = |raw| Price::new(raw, 0).expect("price");
            SeriesBar {
                date: d(iso),
                bar: Bar::new(
                    i64::from(d(iso)) * DAY_NS,
                    p(*close),
                    p(close + close / 50),
                    p(close - close / 50),
                    p(*close),
                    *volume,
                )
                .expect("bar"),
                basis: basis.get(i).copied().unwrap_or(BarBasis::Raw),
            }
        })
        .collect()
}

fn action(instrument: &str, kind: CorporateActionKind, ex: &str, ratio: (i128, i128)) -> RawAction {
    RawAction {
        action_row_id: format!("{instrument}:{}:r0", kind.code()),
        action_id: format!("{instrument}:{}", kind.code()),
        instrument_id: instrument.to_string(),
        kind,
        ex_date: Some(d(ex)),
        record_date: None,
        ratio: Some(Ratio::new(ratio.0, ratio.1).expect("ratio")),
        cash: None,
        knowable: Knowable::At(0),
        ingested_at_ns: 0,
        source_id: "golden".to_string(),
        source_revision: "golden:rev".to_string(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    }
}

fn view(
    instrument: &str,
    market: MarketId,
    bars: &[SeriesBar],
    rows: &[RawAction],
) -> AdjustedSeries {
    let sessions: Vec<i32> = bars.iter().map(|b| b.date).collect();
    let last = bars.last().map_or(0, |b| b.date);
    adjust_series(
        instrument,
        market,
        bars,
        rows,
        &[], // verdicts
        &AsOf {
            at_ns: i64::from(last + 1) * DAY_NS,
            market_date: last + 1,
            mode: ReplayMode::IdealPit,
        },
        &sessions,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view")
}

fn snapshot(name: &str, v: &AdjustedSeries) -> Value {
    json!({
        "lane": name,
        "scale": v.scale,
        "closes": v.bars.iter().map(|b| b.bar.close().raw()).collect::<Vec<_>>(),
        "volumes": v.bars.iter().map(|b| b.bar.volume()).collect::<Vec<_>>(),
        "multipliers": v.bars.iter().map(|b| b.multiplier.to_string()).collect::<Vec<_>>(),
        "cuts": v.cuts.iter().map(|c| json!([c.index, format!("{:?}", c.reason)])).collect::<Vec<_>>(),
        "segments": v.segments(20).iter().map(|s| json!([s.start, s.end, format!("{:?}", s.tail)])).collect::<Vec<_>>(),
        "applied": v.applied.len(),
        "lookahead_risk": v.lookahead_risk,
    })
}

fn lanes() -> Value {
    const KR: &str = "KR-000000014";
    const US: &str = "US-000003829";
    let raw = [BarBasis::Raw; 0];
    let mut out = Vec::new();

    // KR: a close outside the ±30 % limit nothing explains — a cut.
    let kr_breach = lane(
        &[
            ("2026-04-01", 10_000, 1_000),
            ("2026-04-02", 10_100, 1_000),
            ("2026-04-03", 10_200, 1_000),
            ("2026-04-06", 20_000, 3_000),
            ("2026-04-07", 20_100, 2_000),
        ],
        &raw,
    );
    out.push(snapshot(
        "kr_limit_breach",
        &view(KR, MarketId::Kr, &kr_breach, &[]),
    ));

    // KR: a 1:5 consolidation the ledger explains (000180, 2026-04-27).
    let kr_consolidation = lane(
        &[
            ("2026-04-22", 1_425, 103_296),
            ("2026-04-23", 1_439, 56_036),
            ("2026-04-24", 1_440, 213_503),
            ("2026-04-27", 7_130, 65_039),
            ("2026-04-28", 7_310, 68_699),
        ],
        &raw,
    );
    let consolidation = [action(
        KR,
        CorporateActionKind::ReverseSplit,
        "2026-04-27",
        (1, 5),
    )];
    out.push(snapshot(
        "kr_consolidation_explained",
        &view(KR, MarketId::Kr, &kr_consolidation, &consolidation),
    ));

    // KR: a bar nobody can place on a basis — cut on both sides.
    let kr_unknown = lane(
        &[
            ("2026-05-04", 5_000, 1_000),
            ("2026-05-06", 5_050, 1_000),
            ("2026-05-07", 5_100, 1_000),
            ("2026-05-08", 5_150, 1_000),
        ],
        &[
            BarBasis::Raw,
            BarBasis::Unknown,
            BarBasis::Raw,
            BarBasis::Raw,
        ],
    );
    out.push(snapshot(
        "kr_unknown_basis",
        &view(KR, MarketId::Kr, &kr_unknown, &consolidation),
    ));

    // US: a 10:1 split the ledger explains (NFLX, 2025-11-17).
    let us_split = lane(
        &[
            ("2025-11-12", 1_157, 3_922_057),
            ("2025-11-13", 1_154, 4_014_359),
            ("2025-11-14", 1_112, 4_760_713),
            ("2025-11-17", 110, 26_082_730),
            ("2025-11-18", 114, 43_440_565),
        ],
        &raw,
    );
    let split = [action(
        US,
        CorporateActionKind::Split,
        "2025-11-17",
        (10, 1),
    )];
    out.push(snapshot(
        "us_split_explained",
        &view(US, MarketId::Us, &us_split, &split),
    ));

    // US: ordinary days and a +70 % day inside the ratio band — no break.
    let us_plain = lane(
        &[
            ("2026-06-01", 100, 1_000),
            ("2026-06-02", 98, 1_200),
            ("2026-06-03", 166, 9_000),
            ("2026-06-04", 150, 4_000),
            ("2026-06-05", 152, 2_000),
        ],
        &raw,
    );
    out.push(snapshot(
        "us_inside_band",
        &view(US, MarketId::Us, &us_plain, &[]),
    ));
    Value::Array(out)
}

#[test]
fn lanes_no_us_remaining_break_reaches_are_what_the_kernel_gave_before_the_rule() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/adjust_unaffected_lanes.json");
    let got = lanes();
    if std::env::var_os("STOCK_DATA_UPDATE_GOLDEN").is_some() {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&got).expect("json") + "\n",
        )
        .expect("write golden");
    }
    let want: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("golden")).expect("json");
    assert_eq!(got, want);
}
