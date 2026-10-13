//! `overlays.patterns` — the two-line chart patterns of the daily scan
//! (`stock_data::screen::patterns::lines`: ascending · descending · symmetrical
//! triangle, falling wedge, price channel) drawn where they formed, **observe-only**:
//! a display of what the scan's detectors saw, not a signal, score or order input.
//!
//! The detectors judge their input's last bar. The chart asks them as of each of the last
//! [`PATTERN_LOOKBACK`] completed bars (`bars[..=t]` — nothing after `t`) and keeps, per
//! pattern, the latest `t` whose verdict holds with the close of `t` inside both lines
//! (± [`BREAK_PCT`]). Those lines are frozen as of `t` and extended; each later bar's close is
//! judged against them alone, so a break is known at its own bar's close: the first close past
//! a line by more than [`BREAK_PCT`] is the break (`BROKEN_UP` / `BROKEN_DOWN`), lines that
//! meet first end the pattern (`EXPIRED`), otherwise it still holds (`ACTIVE`).
//!
//! Every anchor is a served bar's label, never an index (an incomplete bar dropped before this
//! runs would shift indices); a line starting before the first served bar is cut there
//! (`start_clipped`). Line levels are statistics (two digits past the price scale), not prices.

use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::screen::patterns::lines::{
    self, ChannelType, LineBreak, PatternGeometry, TrendLine,
};
use stock_data::screen::pyf::{Ohlcv, ohlcv_of};

use super::Tf;

/// The `patterns` overlay rule version (bump on any change of a window or threshold).
pub const PATTERN_RULE: &str = "chart-patterns.2026-10-04.1";
/// How many latest completed bars are asked as the judged bar.
pub const PATTERN_LOOKBACK: usize = 60;
/// A close this far past a line (as a fraction of the line) breaks it — the detectors' own
/// breakout margin.
pub const BREAK_PCT: f64 = 0.005;

/// The `patterns` overlay rule in words (the desk shows it as the source note).
pub const PATTERNS_RULE_TEXT: &str = "차트 패턴(stock_data::screen::patterns::lines — 일봉 스캔 검출기와 같은 규칙) — \
    상승·하락·대칭 삼각형, 하락 쐐기, 가격 채널. 최근 완료 일봉 60개 각각을 판정 봉으로 두고 그 봉까지만 넣어 검출기를 돌려, \
    판정이 성립하고 그 봉 종가가 두 선 안(±0.5%)인 가장 최근 봉을 형성 봉으로 잡음. 선은 형성 봉 기준으로 고정해 연장하고, \
    이후 봉은 종가로만 판정: 선을 0.5% 넘어 마감한 첫 봉 = 이탈(위·아래), 두 선이 먼저 만나면 = 소멸, 아니면 = 유지. \
    관측·표시 전용 — 매매 신호·점수·주문 입력 아님";

/// One pattern kind: its wire code from the verdict, the scan engine it is, and whether the
/// verdict holds — `(code, engine, holds, geometry)`.
type Judged = (&'static str, &'static str, bool, PatternGeometry);

fn judge_all(bars: &[Ohlcv]) -> [Option<Judged>; 5] {
    [
        lines::ascending_triangle(bars).map(|(v, g)| {
            (
                "ASC_TRIANGLE",
                "ascending_triangle_engine",
                v.is_ascending_triangle,
                g,
            )
        }),
        lines::descending_triangle(bars).map(|(v, g)| {
            (
                "DESC_TRIANGLE",
                "descending_triangle_engine",
                v.is_descending_triangle,
                g,
            )
        }),
        lines::symmetrical_triangle(bars).map(|(v, g)| {
            (
                "SYM_TRIANGLE",
                "symmetrical_triangle_engine",
                v.is_symmetrical_triangle,
                g,
            )
        }),
        lines::falling_wedge(bars).map(|(v, g)| {
            (
                "FALLING_WEDGE",
                "falling_wedge_engine",
                v.is_falling_wedge,
                g,
            )
        }),
        lines::price_channel(bars).map(|(v, g)| {
            (
                match v.channel_type {
                    ChannelType::Up => "PRICE_CHANNEL_UP",
                    ChannelType::Down => "PRICE_CHANNEL_DOWN",
                    ChannelType::Flat => "PRICE_CHANNEL_FLAT",
                },
                "price_channel_engine",
                v.is_price_channel,
                g,
            )
        }),
    ]
}

/// The close of bar `i` against the frozen lines: past one by more than [`BREAK_PCT`].
fn broke(g: &PatternGeometry, close: f64, i: usize) -> Option<LineBreak> {
    if close > g.upper.at(i) * (1.0 + BREAK_PCT) {
        Some(LineBreak::Up)
    } else if close < g.lower.at(i) * (1.0 - BREAK_PCT) {
        Some(LineBreak::Down)
    } else {
        None
    }
}

/// A pattern found as of `formed` and what the later bars did to its frozen lines.
#[derive(Clone, Debug, PartialEq)]
struct Found {
    code: &'static str,
    engine: &'static str,
    formed: usize,
    geometry: PatternGeometry,
    /// The bar the drawn lines end on (the break, the meeting, or the last bar).
    end: usize,
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Active,
    Broken(LineBreak),
    Expired,
}

/// The latest formation of each kind within the lookback (module doc), oldest kind order.
fn find(bars: &[Ohlcv]) -> Vec<Found> {
    let Some(last) = bars.len().checked_sub(1) else {
        return Vec::new();
    };
    let first = (last + 1).saturating_sub(PATTERN_LOOKBACK);
    let mut found: [Option<Found>; 5] = Default::default();
    for t in (first..=last).rev() {
        if found.iter().all(Option::is_some) {
            break;
        }
        let judged = judge_all(&bars[..=t]);
        for (slot, judged) in found.iter_mut().zip(judged) {
            let Some((code, engine, true, geometry)) = judged else {
                continue;
            };
            if slot.is_some() || broke(&geometry, bars[t].close, t).is_some() {
                continue;
            }
            let (mut end, mut state) = (last, State::Active);
            for (i, bar) in bars.iter().enumerate().skip(t + 1) {
                if geometry.upper.at(i) <= geometry.lower.at(i) {
                    (end, state) = (i, State::Expired);
                    break;
                }
                if let Some(side) = broke(&geometry, bar.close, i) {
                    (end, state) = (i, State::Broken(side));
                    break;
                }
            }
            *slot = Some(Found {
                code,
                engine,
                formed: t,
                geometry,
                end,
                state,
            });
        }
    }
    found.into_iter().flatten().collect()
}

/// A statistic rounded two digits past the price scale (`chart::stat`).
fn level(value: f64, scale: u8) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    let factor = 10f64.powi(i32::from(scale) + 2);
    json!((value * factor).round() / factor)
}

fn line_value(
    line: &TrendLine,
    touches: &[(usize, f64)],
    points: [usize; 3],
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
) -> Value {
    let point = |i: usize| json!({"at": label(i), "level": level(line.at(i), scale)});
    json!({
        "points": points.map(point),
        "touches": touches
            .iter()
            .filter(|(i, _)| *i >= from)
            .map(|&(i, price)| json!({"at": label(i), "level": level(price, scale)}))
            .collect::<Vec<_>>(),
    })
}

fn blank(why: &str) -> Value {
    json!({
        "rule_version": PATTERN_RULE,
        "role": "OBSERVE_ONLY",
        "items": null,
        "blank_reason": why,
    })
}

/// The `patterns` overlay of a chart's completed bars (`bars`, one scale `scale`; the served
/// ones are `bars[from..]`, `label(i)` names `bars[i]`). Daily charts only — the detectors are
/// the daily scan's.
pub(crate) fn patterns_overlay(
    tf: Tf,
    bars: &[Bar],
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
) -> Value {
    if tf != Tf::D1 {
        return blank("차트 패턴은 일봉 차트에서만(검출기 = 일봉 스캔 규칙)");
    }
    if bars.is_empty() {
        return blank("봉 없음");
    }
    let ohlcv = ohlcv_of(bars);
    let last = bars.len() - 1;
    let items: Vec<Value> = find(&ohlcv)
        .into_iter()
        .filter(|f| f.formed >= from)
        .map(|f| {
            let g = &f.geometry;
            let start = g.start.max(from);
            let points = [start, f.formed, f.end];
            let broken = match f.state {
                State::Broken(side) => json!({
                    "at": label(f.end),
                    "direction": if side == LineBreak::Up { "UP" } else { "DOWN" },
                    "close": level(ohlcv[f.end].close, scale),
                    "line": level(
                        if side == LineBreak::Up { g.upper.at(f.end) } else { g.lower.at(f.end) },
                        scale,
                    ),
                    "bars_ago": last - f.end,
                }),
                _ => Value::Null,
            };
            let mut item = json!({
                "code": f.code,
                "engine": f.engine,
                "state": match f.state {
                    State::Active => "ACTIVE",
                    State::Broken(LineBreak::Up) => "BROKEN_UP",
                    State::Broken(LineBreak::Down) => "BROKEN_DOWN",
                    State::Expired => "EXPIRED",
                },
                "formed_at": label(f.formed),
                "bars_since_formed": last - f.formed,
                "start_clipped": g.start < from,
                "upper": line_value(&g.upper, &g.upper_touches, points, from, scale, label),
                "lower": line_value(&g.lower, &g.lower_touches, points, from, scale, label),
                "break": broken,
            });
            // Only a broken pattern has a break (module doc: the first close past a line).
            crate::surface_http::blank::reason_nulls(&mut item, |key: &str| match key {
                "break" => crate::surface_http::blank::not_applicable(match f.state {
                    State::Expired => {
                        "소멸(EXPIRED) — 선 이탈 없이 두 선이 먼저 만나 끝남".to_string()
                    }
                    _ => format!(
                        "유지(ACTIVE) — 형성 뒤 선을 {}% 넘어 마감한 봉 없음",
                        BREAK_PCT * 100.0
                    ),
                }),
                _ => super::unstated("chart overlays.patterns", key),
            });
            item
        })
        .collect();
    json!({
        "rule_version": PATTERN_RULE,
        "role": "OBSERVE_ONLY",
        "lookback": PATTERN_LOOKBACK,
        "break_pct": BREAK_PCT * 100.0,
        "items": items,
        "blank_reason": null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::numeric::{Fixed, Price};

    const DAY_NS: i64 = 86_400_000_000_000;

    fn px(cents: i64) -> Price {
        Fixed::new(cents, 2).unwrap()
    }

    /// A wave converging on 100 for `formed + 1` bars, then `after` closes.
    fn series(formed: usize, after: &[f64]) -> Vec<Bar> {
        let mut closes: Vec<f64> = (0..=formed)
            .map(|i| {
                let x = i as f64;
                100.0 + (24.0 - 0.15 * x).max(1.0) * (std::f64::consts::TAU * x / 14.0).sin()
            })
            .collect();
        closes.extend_from_slice(after);
        closes
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let c = (c * 100.0).round() as i64;
                Bar::new(
                    i as i64 * DAY_NS,
                    px(c),
                    px(c + 40),
                    px(c - 40),
                    px(c),
                    1_000,
                )
                .unwrap()
            })
            .collect()
    }

    fn label(i: usize) -> Value {
        json!(format!("d{i}"))
    }

    fn sym(v: &Value) -> &Value {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["code"] == "SYM_TRIANGLE")
            .expect("symmetrical triangle drawn")
    }

    #[test]
    fn a_holding_triangle_is_active_and_ends_on_the_last_bar() {
        let bars = series(149, &[]);
        let v = patterns_overlay(Tf::D1, &bars, 0, 2, &label);
        let p = sym(&v);
        assert_eq!(p["state"], "ACTIVE");
        assert_eq!(p["formed_at"], "d149");
        assert_eq!(p["upper"]["points"][2]["at"], "d149");
        assert_eq!(p["break"], Value::Null);
    }

    #[test]
    fn a_close_below_the_frozen_lower_line_is_a_break_down_at_its_own_bar() {
        let bars = series(149, &[100.0, 60.0, 61.0]);
        let v = patterns_overlay(Tf::D1, &bars, 0, 2, &label);
        let p = sym(&v);
        assert_eq!(p["state"], "BROKEN_DOWN");
        assert_eq!(p["break"]["at"], "d151");
        assert_eq!(p["break"]["bars_ago"], 1);
        assert_eq!(p["upper"]["points"][2]["at"], "d151");
        // The geometry is the one judged as of its formation bar: the same
        // input cut at that bar draws the same lines up to it.
        let formed = p["formed_at"].as_str().unwrap()[1..]
            .parse::<usize>()
            .unwrap();
        let cut = patterns_overlay(Tf::D1, &bars[..=formed], 0, 2, &label);
        let q = sym(&cut);
        for side in ["upper", "lower"] {
            let head = |v: &Value| v[side]["points"].as_array().unwrap()[..2].to_vec();
            assert_eq!(head(q), head(p));
        }
    }

    #[test]
    fn anchors_before_the_served_bars_are_clipped_and_untouched_by_labels() {
        let bars = series(149, &[]);
        let v = patterns_overlay(Tf::D1, &bars, 120, 2, &label);
        let p = sym(&v);
        assert_eq!(p["start_clipped"], true);
        assert_eq!(p["upper"]["points"][0]["at"], "d120");
        for t in p["upper"]["touches"].as_array().unwrap() {
            let i: usize = t["at"].as_str().unwrap()[1..].parse().unwrap();
            assert!(i >= 120);
        }
    }

    #[test]
    fn other_timeframes_and_empty_series_are_blank_not_empty() {
        let bars = series(149, &[]);
        let w = patterns_overlay(Tf::W1, &bars, 0, 2, &label);
        assert_eq!(w["items"], Value::Null);
        assert!(w["blank_reason"].is_string());
        let e = patterns_overlay(Tf::D1, &[], 0, 2, &label);
        assert_eq!(e["items"], Value::Null);
    }
}
