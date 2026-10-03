//! `overlays.edge_stats` — MEA-16 conditional outcome frequencies on a daily chart
//! (`stock_data::edge`), **observe-only**: a display and research figure, not a signal,
//! score, ranking or order input.
//!
//! * `self` — this instrument's own history: the chart's assembled completed daily bars, cut
//!   into continuous segments and labelled on request (`stock_analysis::edge::instrument_edge`,
//!   well under a millisecond per instrument at the median), so it is as of the chart's last
//!   bar. It reads the bars' price-basis view (DAT-13, `stock_analysis::price_basis`) with no
//!   corporate-action ledger — the stored bars and exactly the MEA-16 cuts: the chart's
//!   `EdgeInput` (built in `chart.rs`) carries no ledger yet, so a split stays a cut here until
//!   it does (`instrument_edge_view` takes the ledger's view), while the `market` rows below are
//!   computed on the ledger by `stock-analysis edge`.
//! * `market` — the same market's cross-section, read from the committed `edge_stats.v1`
//!   partition (`stock-analysis edge`); its own `as_of`. A partition written under another
//!   rule version is not shown.
//! * `zones` — for each listed zone, the event group its next retest (or the retest under way)
//!   is counted in (`stock_data::edge::events::zone_retests`), so the desk can put the group's
//!   rate in the zone's hover. A rate is only ever sent with its sample size and interval; under
//!   the minimum-sample rule it is absent (`NO_ESTIMATE`).

use std::sync::Arc;

use serde_json::{Value, json};
use stock_analysis::edge::{
    DatedEvent, GroupSummary, MarketEdge, instrument_edge, summarize_groups,
};
use stock_analysis::time::{date_label, iso_utc};
use stock_data::bar::Bar;
use stock_data::edge::events::{
    CensorReason, DEFAULT_FVG_HORIZON, DEFAULT_HORIZON, DEFAULT_RETEST_WINDOW, DEFAULT_TARGET_ATR,
    EDGE_EVENT_RULE, EdgeKind, zone_retests,
};
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, SEGMENT_RULE};
use stock_data::edge::stats::{
    EDGE_STATS_RULE, Estimate, MIN_ESTIMATE, MIN_RELIABLE, Quartiles, RECENT_SESSIONS,
};
use stock_data::structure::swings::SwingKind;
use stock_data::structure::zones::{Zone, ZoneSet};

/// What the daily chart hands the overlay.
#[derive(Clone, Debug)]
pub(crate) struct EdgeInput {
    /// `KR` | `US` (the price-break rule).
    pub market: &'static str,
    /// Session date (`Date32`) of every series row.
    pub days: Vec<i32>,
    /// The committed market summaries, `None` when never computed, `Err` when unreadable.
    pub market_stats: Result<Option<Arc<MarketEdge>>, String>,
}

/// The overlay's rule in words (the desk shows it as the source note).
pub const EDGE_RULE_TEXT: &str = "조건부 빈도(MEA-16, stock_data::edge, LuxAlgo edge-stats 방법론의 독립 구현) — 표시·연구 전용, 매매 판단·순위·손절 입력 아님. \
    사건: 존 리테스트(확정 뒤 존에 다시 닿은 봉, 첫 종가 이탈 전까지 · 첫 번째/그 뒤), 오더블록 재방문, BOS 뒤 10봉 안 리테스트, 유동성 스윕, FVG(차트 봉). \
    결과: 사건 봉부터 10봉 안에 존 밖 1 ATR(사건 전 봉의 ATR) 반응이 먼저면 적중, 반대쪽 종가 이탈이 먼저면 실패, 둘 다 없으면 무반응, 한 봉에 둘 다면 판정 불가, \
    창이 데이터 끝·가격 단절·20일 넘는 공백·거래량 0 봉에 걸리면 중도 절단(승패로 세지 않음). 사건 봉은 종가만 봄(봉 안 접촉 이전 고저는 안 씀). FVG = 20봉 안 채움. \
    비율 = 적중 ÷ (적중+실패+무반응). 유효 표본 = 같은 존·겹치는 창(종목 안), 같은 날(시장 단면)을 군집으로 본 분산 보정값. \
    유효 표본 10 미만 = 추정 안 함, 30 미만 = 표본 적음. 신뢰구간 = Wilson 95%. 전후반 = 시간순 반으로 나눈 두 추정의 일치 검정. 최근 = 마지막 250세션";

/// Events listed per group in the instrument's drill-down (latest first).
const DRILL: usize = 8;

fn round(v: f64, places: i32) -> Value {
    if !v.is_finite() {
        return Value::Null;
    }
    let f = 10f64.powi(places);
    json!((v * f).round() / f)
}

fn opt(v: Option<f64>, places: i32) -> Value {
    v.map_or(Value::Null, |v| round(v, places))
}

fn estimate_value(e: &Estimate) -> Value {
    json!({
        "n": e.n,
        "hits": e.hits,
        "n_eff": opt(e.n_eff, 1),
        "clusters": e.clusters,
        "rate": opt(e.rate, 4),
        "ci_lo": opt(e.ci_lo, 4),
        "ci_hi": opt(e.ci_hi, 4),
        "status": e.status.code(),
    })
}

fn quartiles_value(q: Option<&Quartiles>) -> Value {
    q.map_or(
        Value::Null,
        |q| json!({"p25": round(q.p25, 2), "p50": round(q.p50, 2), "p75": round(q.p75, 2)}),
    )
}

fn day(d: i32) -> Value {
    json!(date_label(d))
}

fn group_value(g: &GroupSummary, drill: Option<Vec<&DatedEvent>>) -> Value {
    let s = &g.summary;
    let mut v = json!({
        "kind": g.kind.code(),
        "side": g.side.code(),
        "condition": g.condition.code(),
        "instruments": g.instruments,
        "events": s.events,
        "fails": s.fails,
        "timeouts": s.timeouts,
        "ambiguous": s.ambiguous,
        "censored": s.censored,
        "censored_by": CensorReason::ALL.iter().zip(s.censored_by)
            .map(|(r, n)| (r.code().to_string(), json!(n)))
            .collect::<serde_json::Map<String, Value>>(),
        "overall": estimate_value(&s.overall),
        "halves": s.halves.iter().map(estimate_value).collect::<Vec<_>>(),
        "stable": s.stable,
        "years": s.years.iter().map(|y| {
            let mut e = estimate_value(&y.estimate);
            e["year"] = json!(y.year);
            e
        }).collect::<Vec<_>>(),
        "recent_from": s.recent_from_day.map_or(Value::Null, day),
        "recent": s.recent.as_ref().map_or(Value::Null, estimate_value),
        "bars_to_hit": quartiles_value(s.bars_to_hit.as_ref()),
        "bars_to_fail": quartiles_value(s.bars_to_fail.as_ref()),
        "mfe_atr": quartiles_value(s.mfe_atr.as_ref()),
        "mae_atr": quartiles_value(s.mae_atr.as_ref()),
        "first": s.first_day.map_or(Value::Null, day),
        "last": s.last_day.map_or(Value::Null, day),
    });
    if let Some(events) = drill {
        v["drill"] = json!(
            events
                .iter()
                .map(|d| json!({
                    "at": day(d.day),
                    "outcome": d.event.outcome.code(),
                    "censor": d.event.censor.map(|r| r.code()),
                    "bars": d.event.bars_to_outcome,
                    "resolved_at": d.resolved_day.map_or(Value::Null, day),
                }))
                .collect::<Vec<_>>()
        );
    }
    v
}

/// The zone hover keys (module doc) of the zones the overlay lists.
fn zone_entries(
    set: &ZoneSet,
    visible_from: usize,
    bars: &[Bar],
    days: &[i32],
    last_cut: Option<i32>,
) -> Vec<Value> {
    let n = set.params.per_side;
    let broken: Vec<&Zone> = set
        .broken()
        .into_iter()
        .filter(|z| z.broken_idx.is_some_and(|i| i >= visible_from))
        .take(n)
        .collect();
    let mut listed: Vec<&Zone> = set.supports().into_iter().take(n).collect();
    listed.extend(set.resistances().into_iter().take(n));
    listed.extend(broken);
    listed
        .into_iter()
        .map(|z| {
            let side = if z.origin == SwingKind::Low { "BULL" } else { "BEAR" };
            let base = json!({"zone_id": format!("z{}", z.ordinal), "kind": EdgeKind::ZoneRetest.code(), "side": side});
            let blank = |why: &str| {
                let mut v = base.clone();
                v["condition"] = Value::Null;
                v["blank_reason"] = json!(why);
                v
            };
            if last_cut.is_some_and(|cut| days.get(z.created_idx).is_some_and(|d| *d < cut)) {
                return blank("가격 단절(액면 변경 등) 이전 피벗의 존 — 통계 조건 밖");
            }
            let r = zone_retests(z, bars);
            match r.live_condition() {
                Some((condition, ordinal)) => {
                    let mut v = base.clone();
                    v["condition"] = json!(condition.code());
                    v["ordinal"] = json!(ordinal);
                    v["retests_so_far"] = json!(r.retests.len());
                    v["touching_now"] = json!(r.touching_now);
                    v["blank_reason"] = Value::Null;
                    v
                }
                None => blank("첫 종가 이탈 뒤의 존 — 이 규칙판(이탈 전 리테스트)의 사건 밖"),
            }
        })
        .collect()
}

fn market_value(input: &Result<Option<Arc<MarketEdge>>, String>, market: &str) -> Value {
    let blank = |why: String| json!({"scope": "MARKET", "groups": [], "blank_reason": why});
    match input {
        Err(why) => blank(format!("시장 단면 통계를 읽을 수 없음 — {why}")),
        Ok(None) => blank(format!(
            "시장 단면 통계 미산출 — stock-analysis edge --market {market} 실행 전"
        )),
        Ok(Some(m)) if m.rules.0 != EDGE_EVENT_RULE || m.rules.1 != EDGE_STATS_RULE => {
            blank(format!(
                "시장 단면 통계의 규칙 판본({}·{})이 현재({EDGE_EVENT_RULE}·{EDGE_STATS_RULE})와 달라 보이지 않음 — 다시 계산 필요",
                m.rules.0, m.rules.1
            ))
        }
        Ok(Some(m)) => json!({
            "scope": "MARKET",
            "as_of": day(m.as_of_day),
            "computed_at": iso_utc(m.computed_at_ns),
            "generation": m.generation,
            "source": format!("data/lake/analysis/edge_stats/market={market}"),
            "groups": m.groups.iter().map(|g| group_value(g, None)).collect::<Vec<_>>(),
            "blank_reason": null,
        }),
    }
}

/// The `edge_stats` overlay of a daily chart's completed bars (`bars`, one scale, with their
/// session dates), the zone set the `zones` overlay drew, and the market summaries.
pub(crate) fn edge_overlay(
    bars: &[Bar],
    visible_from: usize,
    zone_set: Option<&ZoneSet>,
    input: &EdgeInput,
) -> Value {
    let mut out = json!({
        "rule_version": EDGE_STATS_RULE,
        "event_rule": EDGE_EVENT_RULE,
        "segment_rule": SEGMENT_RULE,
        "role": "OBSERVE_ONLY",
        "rule": EDGE_RULE_TEXT,
        "params": {
            "horizon_bars": DEFAULT_HORIZON,
            "target_atr": DEFAULT_TARGET_ATR,
            "fvg_horizon_bars": DEFAULT_FVG_HORIZON,
            "bos_retest_window_bars": DEFAULT_RETEST_WINDOW,
            "gap_days": DEFAULT_GAP_DAYS,
            "min_estimate_n_eff": MIN_ESTIMATE,
            "min_reliable_n_eff": MIN_RELIABLE,
            "recent_sessions": RECENT_SESSIONS,
            "ci": "WILSON_95",
        },
        "market": market_value(&input.market_stats, input.market),
    });
    let own = match instrument_edge(bars, &input.days, input.market == "KR", None) {
        Ok(own) => own,
        Err(why) => {
            out["self"] = json!({"scope": "INSTRUMENT", "groups": [], "blank_reason": format!("사건 계산 불가 — {why}")});
            out["zones"] = json!([]);
            out["blank_reason"] = Value::Null;
            return out;
        }
    };
    let groups = summarize_groups(
        &[own.events.as_slice()],
        own.sessions.iter().copied(),
        false,
    );
    let self_groups: Vec<Value> = groups
        .iter()
        .map(|g| {
            let mut mine: Vec<&DatedEvent> = own
                .events
                .iter()
                .filter(|d| {
                    d.event.kind == g.kind
                        && d.event.side == g.side
                        && d.event.condition == g.condition
                })
                .collect();
            mine.sort_by_key(|d| std::cmp::Reverse((d.day, d.event.idx)));
            mine.truncate(DRILL);
            group_value(g, Some(mine))
        })
        .collect();
    out["self"] = json!({
        "scope": "INSTRUMENT",
        "bars": bars.len(),
        "from": own.sessions.first().map_or(Value::Null, |d| day(*d)),
        "to": own.sessions.last().map_or(Value::Null, |d| day(*d)),
        "segments": own.segments,
        "cuts": own.cuts.iter().map(|(d, r)| json!({"at": day(*d), "reason": r.code()})).collect::<Vec<_>>(),
        "groups": self_groups,
        "blank_reason": if groups.is_empty() { json!("이 종목 이력에 사건 없음") } else { Value::Null },
    });
    out["zones"] = match zone_set {
        Some(set) => json!(zone_entries(
            set,
            visible_from,
            bars,
            &input.days,
            own.cuts.last().map(|c| c.0)
        )),
        None => json!([]),
    };
    out["blank_reason"] = Value::Null;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_data::structure::zones::build_zones;
    use stock_domain::numeric::{Fixed, Price};

    const DAY_NS: i64 = 86_400_000_000_000;

    fn px(raw: i64) -> Price {
        Fixed::new(raw, 0).unwrap()
    }

    /// The zone engine's 68-bar fixture (`stock-data/tests/golden_zones.rs`).
    fn fixture() -> Vec<Bar> {
        let mut c = vec![1000i64];
        let ramp = |c: &mut Vec<i64>, to: i64, step: i64| {
            while *c.last().unwrap() != to {
                let v = c.last().unwrap() + step;
                c.push(v);
            }
        };
        ramp(&mut c, 900, -10);
        ramp(&mut c, 1000, 10);
        ramp(&mut c, 900, -10);
        ramp(&mut c, 960, 10);
        ramp(&mut c, 870, -10);
        c.extend([880, 890, 897, 880]);
        ramp(&mut c, 850, -10);
        ramp(&mut c, 1000, 10);
        c.iter()
            .enumerate()
            .map(|(i, &close)| {
                let o = if i == 0 { close } else { c[i - 1] };
                let (h, l) = if i == 0 {
                    (close + 1, close - 1)
                } else if close < o {
                    (o + 1, close - 2)
                } else {
                    (close + 1, o)
                };
                Bar::new(i as i64 * DAY_NS, px(o), px(h), px(l), px(close), 1_000).unwrap()
            })
            .collect()
    }

    #[test]
    fn zone_keys_and_no_rate_without_sample_and_interval() {
        let bars = fixture();
        let days: Vec<i32> = (0..bars.len() as i32).map(|i| 20_000 + i).collect();
        let set = build_zones(&bars, None, None).unwrap();
        let input = EdgeInput {
            market: "KR",
            days,
            market_stats: Ok(None),
        };
        let v = edge_overlay(&bars, 0, Some(&set), &input);
        assert_eq!(v["role"], "OBSERVE_ONLY");
        assert!(
            v["market"]["blank_reason"]
                .as_str()
                .unwrap()
                .contains("미산출")
        );
        let zone = |id: &str| {
            v["zones"]
                .as_array()
                .unwrap()
                .iter()
                .find(|z| z["zone_id"] == id)
                .cloned()
                .unwrap_or_else(|| panic!("{id} not listed: {}", v["zones"]))
        };
        // Zone 0 (resistance): its second retest is under way at the last bar.
        let z0 = zone("z0");
        assert_eq!(
            (z0["side"].as_str(), z0["condition"].as_str()),
            (Some("BEAR"), Some("REPEAT"))
        );
        assert_eq!(z0["ordinal"], 2);
        assert_eq!(z0["touching_now"], true);
        // Zone 3 (support, never retested): its next retest is the first.
        let z3 = zone("z3");
        assert_eq!(
            (z3["side"].as_str(), z3["condition"].as_str()),
            (Some("BULL"), Some("FIRST"))
        );
        // Every rate travels with its sample and interval; NO_ESTIMATE carries none.
        let groups = v["self"]["groups"].as_array().unwrap();
        assert!(!groups.is_empty());
        for g in groups {
            for e in std::iter::once(&g["overall"]).chain(g["halves"].as_array().unwrap()) {
                if e["status"] == "NO_ESTIMATE" {
                    assert!(e["rate"].is_null() && e["ci_lo"].is_null() && e["ci_hi"].is_null());
                } else {
                    assert!(
                        e["rate"].is_number() && e["ci_lo"].is_number() && e["ci_hi"].is_number()
                    );
                    assert!(e["n"].as_u64().unwrap() >= 10);
                }
            }
        }
        // A handful of zone retests in 68 bars: far below the minimum sample.
        let zone_first = groups
            .iter()
            .find(|g| {
                g["kind"] == "ZONE_RETEST" && g["side"] == "BULL" && g["condition"] == "FIRST"
            })
            .unwrap();
        assert_eq!(zone_first["overall"]["status"], "NO_ESTIMATE");
        assert_eq!(zone_first["drill"][0]["at"], date_label(20_030));
    }

    #[test]
    fn broken_zone_is_outside_the_rule() {
        let bars = fixture();
        let days: Vec<i32> = (0..bars.len() as i32).map(|i| 20_000 + i).collect();
        let set = build_zones(&bars, None, None).unwrap();
        // Zone 1 was closed through @43 (reclaimed later): no condition, a reason.
        let entries = zone_entries(&set, 0, &bars, &days, None);
        let z1 = entries
            .iter()
            .find(|z| z["zone_id"] == "z1")
            .expect("z1 listed");
        assert!(z1["condition"].is_null());
        assert!(z1["blank_reason"].is_string());
        // A zone born before a price cut is outside too.
        let cut = zone_entries(&set, 0, &bars, &days, Some(20_067));
        assert_eq!(cut.len(), entries.len());
        assert!(cut.iter().all(|z| z["condition"].is_null()));
    }

    #[test]
    fn market_rows_of_another_rule_version_are_not_shown() {
        let other = MarketEdge {
            market: "KR".into(),
            generation: 3,
            as_of_day: 20_000,
            rules: (
                "edge-events.old".into(),
                EDGE_STATS_RULE.into(),
                SEGMENT_RULE.into(),
            ),
            groups: Vec::new(),
            computed_at_ns: 0,
        };
        let v = market_value(&Ok(Some(Arc::new(other))), "KR");
        assert!(v["groups"].as_array().unwrap().is_empty());
        assert!(v["blank_reason"].as_str().unwrap().contains("규칙 판본"));
        let v = market_value(&Err("disk".into()), "KR");
        assert!(v["blank_reason"].as_str().unwrap().contains("disk"));
    }
}
