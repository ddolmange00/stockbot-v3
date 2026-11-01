//! The AI's scenario adjustment checked against the factory's own rules (`plan/impl/DESK-1101-RUN.md`
//! P1-3; 정민님 2026-11-01 "시나리오 검토해서 더 정교하게 수치 조정").
//!
//! The answer picks the entry, the close-break line `X`, the hard stop `H` and the targets by level
//! menu id (`KEEP` = the scenario's own). [`check`] resolves each pick to its menu price and judges
//! the result by the rules every scenario of `SETUP_SCENARIO_FACTORY_V2` already holds:
//!
//! | code | rule | from |
//! |---|---|---|
//! | `ORDER` | `H < X ≤ E < every target` | the scenario's coordinates |
//! | `X_ROOM` | `E − X ≥ 1 D1 ATR` | `X_MIN_ROOM_ATR_PPM` (2026-10-28, 정민님 "손절을 한 칸으로 놔서") |
//! | `STOP_DISTANCE` | `E − H ≥ 1 D1 ATR` | `STOP_MIN_DISTANCE_ATR_PPM` (FIX-1025 H1, "손절선이 타이트") |
//! | `STOP_WIDTH` | `(E − H) ÷ E ≤ 12 %` | `BREAKOUT_STOP_WIDTH_CAP_PPM` — the widest any package allows (a package's own cap may be tighter; the planner holds it) |
//!
//! Stage 1 stores the check beside the review and the desk shows both columns; the runner keeps the
//! scenario's own numbers. Stage 2 applies only an adjustment that passes here and then the
//! factory again — never one this check refuses.

use serde::Serialize;
use serde_json::Value;
use stock_strategy::lifecycle::{
    BREAKOUT_STOP_WIDTH_CAP_PPM, STOP_MIN_DISTANCE_ATR_PPM, X_MIN_ROOM_ATR_PPM,
};

use super::answer::ScenarioAdjust;
use super::facts::{MenuItem, coordinate};

/// The checker's revision.
pub const ADJUST_RULE: &str = "ai-adjust-check.2026-11-01.1";

/// Prices of the four coordinates.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Coordinates {
    /// `E`.
    pub entry: Option<f64>,
    /// `X`.
    pub invalidation: Option<f64>,
    /// `H`.
    pub stop: Option<f64>,
    /// Targets, nearest first.
    pub targets: Vec<f64>,
}

/// What [`check`] made of an adjustment.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AdjustCheck {
    /// [`ADJUST_RULE`].
    pub rule: &'static str,
    /// The scenario's own.
    pub before: Coordinates,
    /// After the picks.
    pub after: Coordinates,
    /// The coordinates the picks moved (`entry` · `invalidation` · `stop` · `targets`).
    pub changed: Vec<&'static str>,
    /// Each rule the result breaks, `CODE: words`.
    pub failures: Vec<String>,
    /// No failure.
    pub valid: bool,
    /// `(E − H) ÷ E` after, %.
    pub risk_pct: Option<f64>,
    /// `(T1 − E) ÷ (E − H)` after.
    pub rr1: Option<f64>,
    /// `(E − X) ÷ ATR` after.
    pub x_room_atr: Option<f64>,
}

fn pick(id: &str, own: Option<f64>, menu: &[MenuItem]) -> Option<f64> {
    if id == "KEEP" {
        return own;
    }
    menu.iter().find(|m| m.id == id).map(|m| m.price).or(own)
}

/// The adjustment `adjust` of `scenario` checked (module doc), on the menu `menu` and the D1 `atr`.
#[must_use]
pub fn check(
    adjust: &ScenarioAdjust,
    scenario: &Value,
    menu: &[MenuItem],
    atr: Option<f64>,
) -> AdjustCheck {
    let before = Coordinates {
        entry: coordinate(scenario, "entry"),
        invalidation: coordinate(scenario, "structure_floor"),
        stop: coordinate(scenario, "stop"),
        targets: coordinate(scenario, "target").into_iter().collect(),
    };
    let mut targets: Vec<f64> = if adjust.targets.iter().all(|t| t == "KEEP") {
        before.targets.clone()
    } else {
        adjust
            .targets
            .iter()
            .filter(|t| *t != "KEEP")
            .filter_map(|t| menu.iter().find(|m| m.id == *t).map(|m| m.price))
            .collect()
    };
    targets.sort_by(f64::total_cmp);
    targets.dedup();
    let after = Coordinates {
        entry: pick(&adjust.entry, before.entry, menu),
        invalidation: pick(&adjust.invalidation, before.invalidation, menu),
        stop: pick(&adjust.stop, before.stop, menu),
        targets,
    };
    let mut changed = Vec::new();
    for (name, a, b) in [
        ("entry", after.entry, before.entry),
        ("invalidation", after.invalidation, before.invalidation),
        ("stop", after.stop, before.stop),
    ] {
        if a != b {
            changed.push(name);
        }
    }
    if after.targets != before.targets {
        changed.push("targets");
    }
    let mut failures = Vec::new();
    let atr = atr.filter(|a| *a > 0.0);
    let eps = 1e-9;
    if let Some(e) = after.entry {
        if let Some(h) = after.stop
            && h >= e
        {
            failures.push(format!("ORDER: 손절 {h} 이 진입 {e} 이상"));
        }
        if let Some(x) = after.invalidation
            && x > e
        {
            failures.push(format!("ORDER: 무효선 {x} 이 진입 {e} 위"));
        }
        if let (Some(h), Some(x)) = (after.stop, after.invalidation)
            && h >= x
        {
            failures.push(format!("ORDER: 손절 {h} 이 무효선 {x} 이상"));
        }
        for t in &after.targets {
            if *t <= e {
                failures.push(format!("ORDER: 목표 {t} 이 진입 {e} 이하"));
            }
        }
        if let Some(atr) = atr {
            if let Some(x) = after.invalidation {
                let room = f64::from(X_MIN_ROOM_ATR_PPM) / 1e6 * atr;
                if e - x + eps < room {
                    failures.push(format!(
                        "X_ROOM: 진입−무효선 {:.4} < {:.2} ATR ({room:.4})",
                        e - x,
                        f64::from(X_MIN_ROOM_ATR_PPM) / 1e6
                    ));
                }
            }
            if let Some(h) = after.stop {
                let least = f64::from(STOP_MIN_DISTANCE_ATR_PPM) / 1e6 * atr;
                if e - h + eps < least {
                    failures.push(format!(
                        "STOP_DISTANCE: 진입−손절 {:.4} < {:.2} ATR ({least:.4})",
                        e - h,
                        f64::from(STOP_MIN_DISTANCE_ATR_PPM) / 1e6
                    ));
                }
            }
        }
        if let Some(h) = after.stop
            && e > 0.0
        {
            let cap = f64::from(BREAKOUT_STOP_WIDTH_CAP_PPM) / 1e4;
            let width = (e - h) / e * 100.0;
            if width > cap + eps {
                failures.push(format!("STOP_WIDTH: 손절폭 {width:.2}% > {cap:.0}%"));
            }
        }
    } else {
        failures.push("ORDER: 진입가 없음".to_owned());
    }
    let risk_pct = match (after.entry, after.stop) {
        (Some(e), Some(h)) if e > 0.0 => Some((e - h) / e * 100.0),
        _ => None,
    };
    let rr1 = match (after.entry, after.stop, after.targets.first()) {
        (Some(e), Some(h), Some(t)) if e > h => Some((t - e) / (e - h)),
        _ => None,
    };
    let x_room_atr = match (after.entry, after.invalidation, atr) {
        (Some(e), Some(x), Some(atr)) => Some((e - x) / atr),
        _ => None,
    };
    AdjustCheck {
        rule: ADJUST_RULE,
        valid: failures.is_empty(),
        before,
        after,
        changed,
        failures,
        risk_pct,
        rr1,
        x_room_atr,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::select::answer::Sentence;
    use serde_json::json;

    fn menu() -> Vec<MenuItem> {
        [
            ("L01", 110.0),
            ("L02", 104.0),
            ("L03", 100.0),
            ("L04", 97.0),
            ("L05", 99.5),
            ("L06", 93.0),
        ]
        .iter()
        .map(|(id, price)| MenuItem {
            id: (*id).to_owned(),
            kind: "SUPPORT_BAND",
            label: "l".to_owned(),
            price: *price,
            band: None,
        })
        .collect()
    }

    fn scenario() -> Value {
        json!({"coordinates": {
            "entry": {"raw": 100, "scale": 0}, "structure_floor": {"raw": 97, "scale": 0},
            "stop": {"raw": 95, "scale": 0}, "target": null}})
    }

    fn adjust(entry: &str, x: &str, stop: &str, targets: &[&str]) -> ScenarioAdjust {
        ScenarioAdjust {
            entry: entry.to_owned(),
            invalidation: x.to_owned(),
            stop: stop.to_owned(),
            targets: targets.iter().map(|t| (*t).to_owned()).collect(),
            reason: Sentence {
                text: String::new(),
                evidence: Vec::new(),
            },
        }
    }

    #[test]
    fn keep_is_the_scenario_and_a_good_pick_passes() {
        let keep = check(
            &adjust("KEEP", "KEEP", "KEEP", &["KEEP"]),
            &scenario(),
            &menu(),
            Some(2.0),
        );
        assert!(keep.valid, "{keep:?}");
        assert!(keep.changed.is_empty());
        let moved = check(
            &adjust("KEEP", "KEEP", "L06", &["L02", "L01"]),
            &scenario(),
            &menu(),
            Some(2.0),
        );
        assert!(moved.valid, "{moved:?}");
        assert_eq!(moved.after.stop, Some(93.0));
        assert_eq!(moved.after.targets, vec![104.0, 110.0]);
        assert_eq!(moved.changed, vec!["stop", "targets"]);
        assert_eq!(moved.rr1, Some(4.0 / 7.0));
    }

    #[test]
    fn each_rule_refuses_its_case() {
        let codes = |a: ScenarioAdjust, atr: Option<f64>| -> Vec<String> {
            check(&a, &scenario(), &menu(), atr)
                .failures
                .iter()
                .map(|f| f.split(':').next().unwrap_or("").to_owned())
                .collect()
        };
        // A stop above the entry.
        assert!(
            codes(adjust("KEEP", "KEEP", "L02", &["KEEP"]), Some(2.0))
                .contains(&"ORDER".to_owned())
        );
        // X 0.5 under E with an ATR of 2: under the 1 ATR room.
        assert_eq!(
            codes(adjust("KEEP", "L05", "KEEP", &["KEEP"]), Some(2.0)),
            vec!["X_ROOM"]
        );
        // An ATR of 6: X 3 and H 5 under E are both under 1 ATR.
        assert_eq!(
            codes(adjust("KEEP", "KEEP", "KEEP", &["KEEP"]), Some(6.0)),
            vec!["X_ROOM", "STOP_DISTANCE"]
        );
        // A target under the entry.
        assert_eq!(
            codes(adjust("KEEP", "KEEP", "KEEP", &["L04"]), Some(2.0)),
            vec!["ORDER"]
        );
        // No ATR: only the order and the width are judged.
        assert!(codes(adjust("KEEP", "L05", "KEEP", &["KEEP"]), None).is_empty());
        // A width over 12 %.
        let wide = json!({"coordinates": {
            "entry": {"raw": 100, "scale": 0}, "stop": {"raw": 80, "scale": 0}}});
        let c = check(
            &adjust("KEEP", "KEEP", "KEEP", &["KEEP"]),
            &wide,
            &menu(),
            None,
        );
        assert!(
            c.failures.iter().any(|f| f.starts_with("STOP_WIDTH")),
            "{c:?}"
        );
    }
}
