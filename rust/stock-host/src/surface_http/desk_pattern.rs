//! The desk pattern scenario (정민님 2026-10-13 04:1x: "종목검색했을때에는 그 종목은 검색식으로 나온게
//! 아니니까 그 종목 자체의 패턴을 파악해서 알아서 시나리오가 그려지게 하자 데스크에서도"; lead 46): for an
//! instrument the runner holds no candidate scenario of, the scenarios its own daily pattern draws
//! — `source = DESK_PATTERN`, display only (no order, no candidate, no registration).
//!
//! # The same kernels as the runner
//!
//! | step | kernel |
//! |---|---|
//! | verdict | `stock_data::screen::setups::scan_with_geometry` on the last bar's window, the chart's very input (`chart::setups::last_bar_scan`: the lake lane on the view's price basis, the kernels' regular-session volume, the market's money floor) — shared with the chart overlays, judged once (`scan_cached`) |
//! | playbook | `stock_strategy::playbook::of_pair` of each pair the verdict names |
//! | package | the active set's scenario package whose discovery rule lists the pair and which pins `SETUP_SCENARIO_FACTORY_V2` (the deployed playbook versions) |
//! | scenario | `stock_strategy::lifecycle::setup_scenario_v2_at` — scope `rule.scope_of(pair)`, `E` and `X` at the setup fact's precision (six decimals, as the runner's `STRUCTURE.SETUPS` publishes them; the factory puts `E` on the tick by timing and `X` down), the judged bar's session completion as the detection, the request instant as the creation, the D1 ATR14 of the window, the last D1 close as the last price |
//! | levels | `LevelInput::Absent` — the desk reads no `STRUCTURE.CONFLUENCE` fact; stated as `LEVEL_FACT_MISSING:DESK_HAS_NO_CONFLUENCE_READ` (the factory's band rule falls back to the setup's `X`, as the runner's does without the fact) |
//!
//! Every pair is answered, in the kernel's order (no ranking is made here). A pair without a
//! scenario says why: `UNSUPPORTED_PLAYBOOK` (a `PB-EVT` pair — V1 only), `NO_V2_PACKAGE_FOR_PAIR`,
//! or the factory's refusal (`STOP_TOO_WIDE`, …). No pair at all is `NO_SETUP_MATCH` with the
//! count judged; no verdict is the scan's cause (`D1_HISTORY_SHORT:n`, `NO_LAKE_D1`, …).
//!
//! # Priority
//!
//! A runner candidate's scenario comes first: the plan route fills this block only when its
//! coordinates are not the runner's (`symbol_plan::read`).

use serde_json::{Value, json};
use stock_data::calendar::MarketCalendar;
use stock_data::indicators::wilder_atr;
use stock_data::resample::session_interval;
use stock_data::screen::setups::{SETUP_RULE, SETUP_TIMINGS};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_strategy::lifecycle::{
    LevelInput, ScenarioFactory, SetupStage, V2Inputs, V2Source, setup_scenario_v2_at,
};
use stock_strategy::playbook::of_pair;

use super::analysis::chart::setups::LastBarScan;
use super::scenario::ScenarioPackage;

/// Rule version of this block (bump on any change of a step).
pub const DESK_PATTERN_RULE: &str = "desk-pattern.2026-10-13.1";
/// The block's source: the instrument's own pattern, not a runner candidate.
pub const DESK_PATTERN: &str = "DESK_PATTERN";
/// The levels the block reads (module doc).
const LEVELS_CAUSE: &str = "LEVEL_FACT_MISSING:DESK_HAS_NO_CONFLUENCE_READ";

/// A price as text at its own scale.
fn text(price: Fixed) -> String {
    let scale = u32::from(price.scale());
    if scale == 0 {
        return price.raw().to_string();
    }
    let unit = 10_i64.pow(scale);
    let (raw, sign) = if price.raw() < 0 {
        (-price.raw(), "-")
    } else {
        (price.raw(), "")
    };
    format!(
        "{sign}{}.{:0width$}",
        raw / unit,
        raw % unit,
        width = scale as usize
    )
}

/// A setup line at the fact's precision (six decimals).
fn fact_price(value: f64) -> Option<Fixed> {
    let raw = (value * 1e6).round();
    (raw.is_finite() && raw.abs() < 9.0e18)
        .then(|| Fixed::new(raw as i64, 6).ok())
        .flatten()
}

fn cause(code: &str, number: i64, text: impl Into<String>) -> Value {
    json!({"code": code, "number": number, "text": text.into()})
}

/// The block of the plan route (module doc, "Priority"): with a runner candidate's scenario
/// (`runner_first`), the runner's stands and nothing is computed here; else `compute`.
pub(crate) fn block_for(runner_first: bool, compute: impl FnOnce() -> Value) -> Value {
    if runner_first {
        return json!({
            "source": DESK_PATTERN,
            "rule": DESK_PATTERN_RULE,
            "status": "RUNNER_FIRST",
            "scenarios": [],
            "causes": [],
            "status_reason": "러너 후보 시나리오가 있어 그것을 먼저 보인다 — 종목 패턴 시나리오는 계산하지 않음",
        });
    }
    compute()
}

/// The block (module doc): `scan` the chart's last-bar verdict or why none, `packages` the active
/// set's scenario packages, `calendar` the market's, `now_ns` the request.
pub(crate) fn desk_patterns(
    scan: Result<&LastBarScan, &(&'static str, i64, String)>,
    market: MarketId,
    instrument: &str,
    packages: &[ScenarioPackage<'_>],
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> Value {
    let mut block = json!({
        "source": DESK_PATTERN,
        "rule": DESK_PATTERN_RULE,
        "setup_rule": SETUP_RULE,
        "authority": "DISPLAY_ONLY",
        "status": "NONE",
        "scenarios": [],
        "causes": [],
        "levels": {"input": "ABSENT", "cause": LEVELS_CAUSE},
        "rounding": {"entry": "UP_BY_TIMING", "invalidation": "DOWN", "at": "the factory's tick grid"},
    });
    let scan = match scan {
        Ok(scan) => scan,
        Err((code, number, why)) => {
            block["causes"] = json!([cause(code, *number, why.clone())]);
            return block;
        }
    };
    let (Some(last), Some(day)) = (scan.bars.last(), scan.days.last()) else {
        block["causes"] = json!([cause("D1_HISTORY_SHORT", 0, "판정 봉 없음")]);
        return block;
    };
    let date = chrono::NaiveDate::from_num_days_from_ce_opt(*day + 719_163);
    let completed = date.and_then(|date| {
        session_interval(Timeframe::D1, calendar, date)
            .ok()
            .flatten()
            .map(|interval| interval.end_ns)
    });
    block["as_of"] = json!(date.map(|date| date.to_string()));
    block["last_price"] = json!(text(last.close()));
    block["last_price_basis"] = json!("D1_CLOSE");
    let Some(detected_at_ns) = completed else {
        block["causes"] = json!([cause("CALENDAR_UNKNOWN", 1, "판정 봉의 세션을 달력이 모름")]);
        return block;
    };
    let Some(atr_14) = wilder_atr(&scan.bars, 14).ok().flatten() else {
        block["causes"] = json!([cause(
            "D1_HISTORY_SHORT",
            i64::try_from(scan.bars.len()).unwrap_or(i64::MAX),
            "ATR14 을 셀 일봉이 모자람"
        )]);
        return block;
    };
    if scan.hits.is_empty() {
        block["causes"] = json!([cause(
            "NO_SETUP_MATCH",
            i64::try_from(SETUP_TIMINGS.len()).unwrap_or(i64::MAX),
            format!(
                "판정 봉({})에 맞는 셋업 쌍 없음 — {}개 쌍 판정",
                block["as_of"].as_str().unwrap_or("—"),
                SETUP_TIMINGS.len()
            )
        )]);
        return block;
    }
    let mut scenarios = Vec::new();
    for geometry in scan.hits.iter() {
        let hit = &geometry.hit;
        let pair = (hit.setup, hit.timing);
        let mut row = json!({
            "setup": hit.setup,
            "timing": hit.timing.code(),
            "fired": hit.fired,
            "bucket": hit.bucket.code(),
        });
        let playbook = of_pair(hit.setup, hit.timing);
        row["playbook"] = json!(playbook.map(|p| p.code()));
        if playbook.and_then(|p| p.variant()).is_none() {
            row["status"] = json!("NO_SCENARIO");
            row["cause"] = cause(
                "UNSUPPORTED_PLAYBOOK",
                1,
                "PB-EVT 쌍은 플레이북 공장(V2)이 그리지 않음 — 러너는 V1 공장으로 그린다",
            );
            scenarios.push(row);
            continue;
        }
        let package = packages.iter().find(|(_, ir, rule, _)| {
            matches!(ScenarioFactory::of(ir), Ok(ScenarioFactory::SetupV2))
                && rule.pairs().contains(&pair)
        });
        let Some((strategy_id, ir, rule, _)) = package else {
            row["status"] = json!("NO_SCENARIO");
            row["cause"] = cause(
                "NO_V2_PACKAGE_FOR_PAIR",
                1,
                "활성 패키지 중 이 쌍을 덮는 플레이북(V2) 패키지가 없음",
            );
            scenarios.push(row);
            continue;
        };
        row["package"] = json!(format!("{strategy_id}@{}", ir.identity.version));
        let (Some(scope), Some(entry), Some(invalidation)) = (
            rule.scope_of(pair),
            fact_price(hit.entry),
            fact_price(hit.invalidation),
        ) else {
            row["status"] = json!("NO_SCENARIO");
            row["cause"] = cause("KERNEL_INPUT", 1, "셋업 선을 가격으로 옮길 수 없음");
            scenarios.push(row);
            continue;
        };
        let inputs = V2Inputs {
            market,
            last_price: last.close(),
            atr_14,
            source: V2Source::Setup {
                entry,
                invalidation,
                detected_at_ns,
                timing: hit.timing,
                stage: SetupStage::First,
            },
            levels: LevelInput::Absent,
        };
        match setup_scenario_v2_at(
            ir,
            &scope,
            format!("desk:{instrument}:{scope}"),
            now_ns,
            &inputs,
            calendar,
        ) {
            Ok(drawn) => {
                let facts = &drawn.scenario.facts;
                row["status"] = json!("SCENARIO");
                row["variant"] = json!(drawn.variant.code());
                row["entry"] = json!(text(facts.entry_price));
                row["hard_stop"] = json!(facts.stop_price.map(text));
                row["invalidation"] = json!(facts.structure_floor.map(text));
                row["target"] = json!(facts.target_price.map(text));
                row["expiry_at_ns"] = json!(facts.expiry_at_ns);
                row["x_source"] = json!(drawn.x_source.code());
                row["stale_breakout"] = json!(drawn.stale_breakout);
                row["entry_unreachable"] = json!(drawn.entry_unreachable);
                row["ladder_legs"] = json!(
                    facts
                        .ladder_legs
                        .iter()
                        .map(|leg| text(*leg))
                        .collect::<Vec<_>>()
                );
            }
            Err(refusal) => {
                row["status"] = json!("NO_SCENARIO");
                row["cause"] = cause(refusal.code(), 1, refusal.to_string());
            }
        }
        scenarios.push(row);
    }
    if scenarios.iter().any(|row| row["status"] == "SCENARIO") {
        block["status"] = json!("SCENARIOS");
    }
    block["scenarios"] = json!(scenarios);
    block
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use chrono::{Datelike, NaiveDate};
    use stock_data::bar::Bar;
    use stock_data::calendar::TradingDaySet;
    use stock_data::screen::setups::{
        Archetype, Bucket, GeometryHit, SetupGeometry, SetupHit, Timing,
    };
    use stock_domain::numeric::Price;
    use stock_strategy::ir::{NormalizedStrategyIr, RuntimeState};
    use stock_strategy::registry::policy::DiscoveryRule;

    use super::*;

    const S03S_120: &str =
        include_str!("../../../../strategies/packages/S03S_SWING_PULLBACK_BUY/1.2.0/strategy.toml");

    fn ir() -> NormalizedStrategyIr {
        let ctx = crate::packages::context(0).expect("context");
        stock_strategy::compile(S03S_120, &ctx)
            .expect("S03S 1.2.0 compiles")
            .frozen
            .ir
    }

    fn calendar() -> TradingDaySet {
        let (first, last) = (
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        );
        let open: BTreeSet<NaiveDate> = first
            .iter_days()
            .take_while(|day| *day <= last)
            .filter(|day| day.weekday().num_days_from_monday() < 5)
            .collect();
        TradingDaySet::kr(open, (first, last), "desk-pattern").expect("calendar")
    }

    /// Eighty weekday sessions to 2026-10-12, closes around 10,200 (ATR ≈ 200).
    fn scan(hits: Vec<GeometryHit>) -> LastBarScan {
        let days: Vec<NaiveDate> = NaiveDate::from_ymd_opt(2026, 6, 1)
            .unwrap()
            .iter_days()
            .take_while(|day| *day <= NaiveDate::from_ymd_opt(2026, 10, 12).unwrap())
            .filter(|day| day.weekday().num_days_from_monday() < 5)
            .collect();
        let days = &days[days.len() - 80..];
        let p = |raw: i64| Price::new(raw, 0).unwrap();
        let bars = days
            .iter()
            .enumerate()
            .map(|(k, day)| {
                let close = 10_200 + if k % 2 == 0 { 50 } else { -50 };
                let ts = day
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp_nanos_opt()
                    .unwrap();
                Bar::new(
                    ts,
                    p(close),
                    p(close + 100),
                    p(close - 100),
                    p(close),
                    100_000,
                )
                .unwrap()
            })
            .collect();
        LastBarScan {
            bars,
            days: days
                .iter()
                .map(|day| {
                    i32::try_from((*day - NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()).num_days())
                        .unwrap()
                })
                .collect(),
            hits: Arc::new(hits),
        }
    }

    fn c2_hit() -> GeometryHit {
        GeometryHit {
            hit: SetupHit {
                setup: "C2_EMA21_PULLBACK",
                archetype: Archetype::Pullback,
                playbook: "S03S",
                timing: Timing::LimitAtLine,
                entry: 10_000.0,
                invalidation: 9_700.0,
                hard_stop: 9_600.0,
                atr: 200.0,
                close: 10_150.0,
                fired: false,
                bucket: Bucket::Ready,
            },
            geometry: SetupGeometry {
                start: 0,
                as_of: 79,
                lines: Vec::new(),
                boxes: Vec::new(),
                pivots: Vec::new(),
            },
        }
    }

    /// 정민님 04:1x: a searched instrument the runner holds no candidate of gets the scenario its own
    /// pattern draws — the deployed V2 package of the pair, `source = DESK_PATTERN`, display only.
    #[test]
    fn a_non_candidate_gets_its_own_patterns_scenario() {
        let ir = ir();
        let rule = DiscoveryRule::of(ir.discovery.policy_ref.as_ref().unwrap()).unwrap();
        let packages = vec![("S03S_SWING_PULLBACK_BUY", &ir, rule, RuntimeState::Active)];
        let scan = scan(vec![c2_hit()]);
        let block = desk_patterns(
            Ok(&scan),
            MarketId::Kr,
            "005930",
            &packages,
            &calendar(),
            scan.bars.last().unwrap().ts_ns() + 86_400_000_000_000,
        );
        assert_eq!(block["source"], DESK_PATTERN);
        assert_eq!(block["authority"], "DISPLAY_ONLY");
        assert_eq!(block["status"], "SCENARIOS", "{block}");
        let row = &block["scenarios"][0];
        assert_eq!(row["status"], "SCENARIO", "{row}");
        assert_eq!(row["package"], "S03S_SWING_PULLBACK_BUY@1.2.0");
        assert_eq!(row["playbook"], "PB_PULL");
        assert_eq!(row["entry"], "10000");
    }

    /// No pair on the judged bar is a cause with the count judged, never a bare "no scenario".
    #[test]
    fn no_pair_says_why() {
        let ir = ir();
        let rule = DiscoveryRule::of(ir.discovery.policy_ref.as_ref().unwrap()).unwrap();
        let packages = vec![("S03S_SWING_PULLBACK_BUY", &ir, rule, RuntimeState::Active)];
        let scan = scan(Vec::new());
        let block = desk_patterns(Ok(&scan), MarketId::Kr, "005930", &packages, &calendar(), 0);
        assert_eq!(block["status"], "NONE");
        assert_eq!(block["causes"][0]["code"], "NO_SETUP_MATCH");
        assert_eq!(
            block["causes"][0]["number"],
            i64::try_from(SETUP_TIMINGS.len()).unwrap()
        );
    }

    /// A runner candidate's scenario comes first: nothing is computed for the desk.
    #[test]
    fn the_runners_scenario_comes_first() {
        let block = block_for(true, || panic!("computed although the runner holds one"));
        assert_eq!(block["status"], "RUNNER_FIRST");
        let computed = block_for(false, || json!({"status": "NONE"}));
        assert_eq!(computed["status"], "NONE");
    }
}
