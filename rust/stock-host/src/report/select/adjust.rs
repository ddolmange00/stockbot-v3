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
//! | `STOP_WIDTH` | `(E − H) ÷ E ≤` the candidate's cap | [`WidthCap`] — the cap the planner holds the draft to, read from the deployed package ([`package_cap`]); 20 % when it cannot be read, with why ([`WidthCap::fallback`]) |
//!
//! The width cap was 12 % for every candidate until 11-02 (`BREAKOUT_STOP_WIDTH_CAP_PPM`, a
//! breakout's): the packages declare `stop_width_cap_pct` up to 20 % and the ladder profiles 30 %,
//! so a pick inside a package's own cap was refused here.
//!
//! Stage 1 stores the check beside the review and the desk shows both columns; the runner keeps the
//! scenario's own numbers. Stage 2 applies only an adjustment that passes here and then the
//! factory again — never one this check refuses.

use serde::Serialize;
use serde_json::Value;
use stock_domain::candidate::CandidateId;
use stock_strategy::lifecycle::{
    BREAKOUT_STOP_WIDTH_CAP_PPM, STOP_MIN_DISTANCE_ATR_PPM, ScenarioFactory, X_MIN_ROOM_ATR_PPM,
};
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::ai_selection::AI_ADJUST_INVALID;
use stock_strategy::registry::policy::DiscoveryRule;
use stock_strategy::registry::store::ActiveSet;

use super::answer::ScenarioAdjust;
use super::candidates::Candidate;
use super::facts::{MenuItem, coordinate};
use crate::surface_http::runtime::RuntimeConfig;

/// The checker's revision.
pub const ADJUST_RULE: &str = "ai-adjust-check.2026-11-02.1";

/// The width cap when the candidate's package cannot be read: 20 % of `E` — the ceiling a package's
/// `stop_width_cap_pct` may declare (`stock_strategy::policy_params` `MAX_STOP_WIDTH_CAP_PPM`).
pub const FALLBACK_STOP_WIDTH_CAP_PPM: u32 = 200_000;

/// The `STOP_WIDTH` cap a check holds `E − H` to, and where it was read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WidthCap {
    /// ppm of `E`.
    pub ppm: u32,
    /// Where it came from, in words (the package and the rule read, or why the fallback).
    pub source: String,
}

impl WidthCap {
    /// [`FALLBACK_STOP_WIDTH_CAP_PPM`] with why the candidate's own cap was not read.
    #[must_use]
    pub fn fallback(why: &str) -> WidthCap {
        WidthCap {
            ppm: FALLBACK_STOP_WIDTH_CAP_PPM,
            source: format!("기본 20 % — 후보 패키지의 상한을 읽지 못함: {why}"),
        }
    }
}

/// The cap the planner holds `cand`'s draft to (`plan.rs` `trigger_size`), read from the package
/// of the scenario's candidate id in `set` (the members and the held versions):
///
/// 1. the ladder profile governing the candidate's pair (`D1_SETUP_<SETUP>_<Tn>`) in its market —
///    the profile's `ladder_profile_stop_width_cap_pct`;
/// 2. else the package's §4-1 `stop_width_cap_pct`, raised to the breakout cap
///    (`BREAKOUT_STOP_WIDTH_CAP_PPM`, 12 %) for a PB-BRK · PB-BRK-PB · PB-MOM scenario of
///    `SETUP_SCENARIO_FACTORY_V2` (`plan.rs` `draft_x_model`);
/// 3. else (no §4-1 model) the planner's §6 cap (`plan::MAX_STOP_WIDTH_BP`, 8 %).
///
/// Not mirrored: the planner waives a B or C stock's ladder on a pullback or breakout family
/// (`profile::ladder_waived`) and then holds it to step 2's cap — a narrower one. This check is
/// stored and shown only (stage 1); stage 2 runs the factory again before any pick applies.
///
/// # Errors
///
/// Why the package's cap cannot be read (no candidate id, a package the set does not hold, a
/// position policy that does not read).
pub fn package_cap(set: &ActiveSet, cand: &Candidate) -> Result<WidthCap, String> {
    let text = cand.scenario["candidate_id"]
        .as_str()
        .ok_or_else(|| "시나리오에 candidate_id 없음".to_owned())?;
    let id =
        CandidateId::parse(text).map_err(|e| format!("candidate_id {text} 를 읽지 못함 — {e}"))?;
    let package = format!("{}@{}", id.strategy_id(), id.strategy_version());
    let ir = set
        .loaded()
        .map(|member| &member.verified.compiled.frozen.ir)
        .find(|ir| {
            ir.identity.strategy_id == id.strategy_id()
                && ir.identity.version == id.strategy_version()
        })
        .ok_or_else(|| format!("러너 배포에 패키지 {package} 없음"))?;
    let params = stock_strategy::position_policy_params(ir)
        .map_err(|e| format!("패키지 {package} 의 포지션 정책을 읽지 못함 — {e}"))?;
    let pair = ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .and_then(|rule| rule.pair_of_scope(id.structural_scope()));
    if let Some((setup, timing)) = pair
        && let Some(profile) = params
            .invalidation_model()
            .and_then(|_| params.profile_for(setup, timing, cand.market))
    {
        return Ok(WidthCap {
            ppm: profile.stop_width_cap_ppm(),
            source: format!(
                "{package} {setup} {} 사다리 프로필 상한 (ladder_profile_stop_width_cap_pct)",
                timing.short()
            ),
        });
    }
    let Some(model) = params.invalidation_model() else {
        return Ok(WidthCap {
            ppm: crate::composition::plan::MAX_STOP_WIDTH_BP * 100,
            source: format!("{package} 에 §4-1 손절 폭 상한 없음 — 계획기 §6 상한"),
        });
    };
    let breakout = Playbook::ALL
        .into_iter()
        .find(|playbook| playbook.code() == cand.setup)
        .is_some_and(|playbook| {
            matches!(playbook, Playbook::Brk | Playbook::BrkPb | Playbook::Mom)
        })
        && ScenarioFactory::of(ir) == Ok(ScenarioFactory::SetupV2);
    if breakout && model.stop_width_cap_ppm() < BREAKOUT_STOP_WIDTH_CAP_PPM {
        return Ok(WidthCap {
            ppm: BREAKOUT_STOP_WIDTH_CAP_PPM,
            source: format!(
                "{package} {} 돌파 계열 상한 (BREAKOUT_STOP_WIDTH_CAP_PPM, 패키지 상한보다 넓음)",
                cand.setup
            ),
        });
    }
    Ok(WidthCap {
        ppm: model.stop_width_cap_ppm(),
        source: format!("{package} 패키지 상한 (stop_width_cap_pct)"),
    })
}

/// [`package_cap`] of `cand` in `set`, else [`WidthCap::fallback`] with why.
#[must_use]
pub fn width_cap_in(set: &ActiveSet, cand: &Candidate) -> WidthCap {
    package_cap(set, cand).unwrap_or_else(|why| WidthCap::fallback(&why))
}

/// [`width_cap_in`] over the runner's active set of `runtime` (`surface_http::scenario::active_set`,
/// read once a process while its pointer holds), else [`WidthCap::fallback`] with why.
#[must_use]
pub fn width_cap(runtime: &RuntimeConfig, cand: &Candidate, now_ns: i64) -> WidthCap {
    match crate::surface_http::scenario::active_set(runtime, now_ns) {
        Ok((set, _)) => width_cap_in(&set, cand),
        Err(why) => WidthCap::fallback(&format!("러너 패키지를 읽지 못함 — {why}")),
    }
}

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
    /// The `STOP_WIDTH` cap held to, % of `E` ([`WidthCap`]).
    pub cap_pct: f64,
    /// Where the cap was read ([`WidthCap::source`]).
    pub cap_source: String,
}

fn pick(id: &str, own: Option<f64>, menu: &[MenuItem]) -> Option<f64> {
    if id == "KEEP" {
        return own;
    }
    menu.iter().find(|m| m.id == id).map(|m| m.price).or(own)
}

/// The adjustment `adjust` of `scenario` checked (module doc), on the menu `menu`, the D1 `atr` and
/// the candidate's width cap `cap` ([`width_cap`]).
#[must_use]
pub fn check(
    adjust: &ScenarioAdjust,
    scenario: &Value,
    menu: &[MenuItem],
    atr: Option<f64>,
    cap: &WidthCap,
) -> AdjustCheck {
    let cap_pct = f64::from(cap.ppm) / 1e4;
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
            let width = (e - h) / e * 100.0;
            if width > cap_pct + eps {
                let shown = if cap_pct.fract() == 0.0 {
                    format!("{cap_pct:.0}")
                } else {
                    format!("{cap_pct:.1}")
                };
                failures.push(format!("STOP_WIDTH: 손절폭 {width:.2}% > {shown}%"));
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
        cap_pct,
        cap_source: cap.source.clone(),
    }
}

/// A review's verdict written lower than the AI gave it (D8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Demotion {
    /// The AI's verdict (`FINAL`).
    pub from: &'static str,
    /// The verdict written (`WATCH`).
    pub to: &'static str,
    /// [`AI_ADJUST_INVALID`].
    pub cause: &'static str,
    /// The checker's failures, `CODE: words`.
    pub failures: Vec<String>,
}

/// The coordinates whose move makes an adjustment one a `FINAL` rests on (D8): the prices the
/// runner would trade at — not the targets.
const PRICE_COORDINATES: [&str; 3] = ["entry", "invalidation", "stop"];

/// The scenario's own numbers checked ([`check`] of a `KEEP` adjustment).
#[must_use]
pub fn own(scenario: &Value, menu: &[MenuItem], atr: Option<f64>, cap: &WidthCap) -> AdjustCheck {
    let keep = ScenarioAdjust {
        entry: "KEEP".to_owned(),
        invalidation: "KEEP".to_owned(),
        stop: "KEEP".to_owned(),
        targets: vec!["KEEP".to_owned()],
        reason: super::answer::Sentence {
            text: String::new(),
            evidence: Vec::new(),
        },
    };
    check(&keep, scenario, menu, atr, cap)
}

/// D8 (정민님 2026-11-03 "권장대로", `stock_strategy::playbook::ai_selection::AI_ADJUST_INVALID`):
/// a `FINAL` given on an adjustment that moved a price the runner trades at (`E` · `X` · `H`) and
/// broke a rule the scenario's own numbers (`own`, [`own`]) keep is written `WATCH` — the AI said
/// yes to its numbers, not to the scenario's the runner would trade. A failure the scenario
/// already has (its own `E − X` under 1 ATR today) is no fault of the adjustment, and a
/// targets-only pick moves no traded price: neither demotes (11-02/03 stored reviews: the broad
/// rule took KR 11-03 20 of 54 finals, 6 of them so; this one 14, every one an `E` lowered through
/// the 1 ATR `X` room). `None` for any other verdict. Only ever narrows.
#[must_use]
pub fn demotion(final_grade: &str, picked: &AdjustCheck, own: &AdjustCheck) -> Option<Demotion> {
    let code = |failure: &String| failure.split(':').next().unwrap_or_default().to_owned();
    let kept: std::collections::BTreeSet<String> = own.failures.iter().map(code).collect();
    let introduced: Vec<String> = picked
        .failures
        .iter()
        .filter(|f| !kept.contains(&code(f)))
        .cloned()
        .collect();
    let moved = picked.changed.iter().any(|c| PRICE_COORDINATES.contains(c));
    (final_grade == "FINAL" && moved && !introduced.is_empty()).then_some(Demotion {
        from: "FINAL",
        to: "WATCH",
        cause: AI_ADJUST_INVALID,
        failures: introduced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::select::answer::Sentence;
    use serde_json::json;
    use stock_domain::market::MarketId;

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

    fn cap(pct: u32) -> WidthCap {
        WidthCap {
            ppm: pct * 10_000,
            source: format!("test {pct}%"),
        }
    }

    #[test]
    fn keep_is_the_scenario_and_a_good_pick_passes() {
        let keep = check(
            &adjust("KEEP", "KEEP", "KEEP", &["KEEP"]),
            &scenario(),
            &menu(),
            Some(2.0),
            &cap(20),
        );
        assert!(keep.valid, "{keep:?}");
        assert!(keep.changed.is_empty());
        assert_eq!(keep.cap_pct, 20.0);
        assert_eq!(keep.cap_source, "test 20%");
        let moved = check(
            &adjust("KEEP", "KEEP", "L06", &["L02", "L01"]),
            &scenario(),
            &menu(),
            Some(2.0),
            &cap(20),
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
            check(&a, &scenario(), &menu(), atr, &cap(20))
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
    }

    /// 11-02 audit: the width is judged against the candidate's own cap, not a breakout's 12 %
    /// for every name — a 20 % stop passes a 20 % package cap and a 30 % ladder profile and fails
    /// a 12 % one; 25 % passes only the profile.
    #[test]
    fn the_width_is_held_to_the_candidates_cap() {
        let wide = |stop: i64, cap: &WidthCap| {
            let scenario = json!({"coordinates": {
                "entry": {"raw": 100, "scale": 0}, "stop": {"raw": stop, "scale": 0}}});
            check(
                &adjust("KEEP", "KEEP", "KEEP", &["KEEP"]),
                &scenario,
                &menu(),
                None,
                cap,
            )
            .failures
        };
        assert!(wide(80, &cap(20)).is_empty());
        assert!(wide(80, &cap(30)).is_empty());
        assert_eq!(wide(80, &cap(12)), vec!["STOP_WIDTH: 손절폭 20.00% > 12%"]);
        assert_eq!(wide(75, &cap(20)), vec!["STOP_WIDTH: 손절폭 25.00% > 20%"]);
        assert!(wide(75, &cap(30)).is_empty());
        let half = WidthCap {
            ppm: 125_000,
            source: "s".into(),
        };
        assert_eq!(wide(80, &half), vec!["STOP_WIDTH: 손절폭 20.00% > 12.5%"]);
        let fallback = WidthCap::fallback("러너 배포에 패키지 S06@1.6.0 없음");
        assert_eq!(fallback.ppm, 200_000);
        assert!(fallback.source.contains("S06@1.6.0"), "{}", fallback.source);
    }

    /// `source` compiled and re-verified the way activation does, as the only member of a set.
    fn deployed(source: &str) -> ActiveSet {
        use stock_strategy::ir::RuntimeState;
        use stock_strategy::registry::store::ActiveMember;
        let source = source.replace("\r\n", "\n");
        let ctx = crate::packages::context(1_762_000_000_000_000_000).expect("context");
        let (_, artifacts) =
            stock_strategy::compile_and_lower(&source, &ctx).expect("the package compiles");
        let verified =
            stock_strategy::load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves it");
        let id = verified.compiled.frozen.ir.identity.strategy_id.clone();
        ActiveSet {
            revision: 1,
            held: Default::default(),
            members: [(
                id,
                ActiveMember {
                    package_id: verified.compiled.package_hash.clone(),
                    runtime_state: RuntimeState::Active,
                    verified,
                },
            )]
            .into_iter()
            .collect(),
        }
    }

    fn candidate(setup: &str, candidate_id: Option<&str>) -> Candidate {
        Candidate {
            market: MarketId::Kr,
            session: chrono::NaiveDate::from_ymd_opt(2026, 11, 3).expect("day"),
            symbol: "KRX:005930".into(),
            setup: setup.into(),
            strategies: Vec::new(),
            card_grade: "A".into(),
            score_ppm: 0,
            s_ppm: None,
            p_ppm: None,
            w_ppm: None,
            indicators: json!([]),
            scenario: candidate_id.map_or_else(|| json!({}), |id| json!({"candidate_id": id})),
            stock_grade: "A".into(),
            stock_grade_basis: Value::Null,
            gate_verdict: None,
            gate_codes: None,
        }
    }

    /// The cap the planner holds a draft to, read from the deployed package of the scenario's
    /// candidate: the ladder profile's on a pair it governs (S12 C7 T4: 30 %), the package's
    /// `stop_width_cap_pct` (S04: 20 %), raised to the breakout cap on a PB-BRK scenario of a
    /// narrower package (8 % → 12 %) but not on a PB-PULL one; a package the set does not hold or
    /// a scenario without a candidate id is the 20 % fallback with why.
    #[test]
    fn the_cap_is_read_from_the_candidates_package() {
        const S12: &str = include_str!(
            "../../../../../strategies/packages/S12_STRUCTURE_PULLBACK/1.6.0/strategy.toml"
        );
        const S04: &str = include_str!(
            "../../../../../strategies/packages/S04_SWING_BREAKOUT/1.14.0/strategy.toml"
        );
        const S12_C7: &str =
            "KRX:005930:S12_STRUCTURE_PULLBACK@1.6.0:D1_SETUP_C7_FIB_618_RETRACE_T4:DAYS:1";
        const S04_A2: &str =
            "KRX:005930:S04_SWING_BREAKOUT@1.14.0:D1_SETUP_A2_BOX_BREAKOUT_T2:DAYS:1";
        let s12 = deployed(S12);
        let profiled = package_cap(&s12, &candidate("PB_PULL", Some(S12_C7))).expect("read");
        assert_eq!(profiled.ppm, 300_000, "{profiled:?}");
        assert!(profiled.source.contains("사다리 프로필"), "{profiled:?}");

        let s04 = deployed(S04);
        let own = package_cap(&s04, &candidate("PB_BRK", Some(S04_A2))).expect("read");
        assert_eq!(own.ppm, 200_000, "{own:?}");
        assert!(own.source.contains("stop_width_cap_pct"), "{own:?}");

        let narrow = S04.replace("stop_width_cap_pct = 20.0", "stop_width_cap_pct = 8.0");
        assert_ne!(narrow, S04, "the cap line is in the package");
        let s04_narrow = deployed(&narrow);
        let raised = package_cap(&s04_narrow, &candidate("PB_BRK", Some(S04_A2))).expect("read");
        assert_eq!(raised.ppm, BREAKOUT_STOP_WIDTH_CAP_PPM, "{raised:?}");
        let pull = package_cap(&s04_narrow, &candidate("PB_PULL", Some(S04_A2))).expect("read");
        assert_eq!(pull.ppm, 80_000, "{pull:?}");

        let elsewhere = width_cap_in(&s04, &candidate("PB_PULL", Some(S12_C7)));
        assert_eq!(elsewhere.ppm, FALLBACK_STOP_WIDTH_CAP_PPM);
        assert!(
            elsewhere.source.contains("S12_STRUCTURE_PULLBACK@1.6.0"),
            "{elsewhere:?}"
        );
        let unnamed = width_cap_in(&s04, &candidate("PB_BRK", None));
        assert_eq!(unnamed.ppm, FALLBACK_STOP_WIDTH_CAP_PPM);
        assert!(unnamed.source.contains("candidate_id"), "{unnamed:?}");
    }

    /// D8 on 11-03's 039200 (OVERHAUL-1103 O-14 (a)): the AI made it final on `E` 36,000; the
    /// checker refuses that for `X` room 0.42 ATR — written `WATCH`. The record gives `X` 35,250,
    /// the chase limit 37,700 (= `E` × 1.015 → `E` 37,150), the picked `E` and the room; `H`
    /// 33,900, `T1` 40,000 and the ATR 1,786 are set to fit them.
    #[test]
    fn a_final_on_a_refused_adjustment_is_a_watch() {
        let scenario = json!({"coordinates": {
            "entry": {"raw": 37150, "scale": 0}, "structure_floor": {"raw": 35250, "scale": 0},
            "stop": {"raw": 33900, "scale": 0}, "target": {"raw": 40000, "scale": 0}}});
        let menu = vec![MenuItem {
            id: "L03".to_owned(),
            kind: "SUPPORT_BAND",
            label: "지지".to_owned(),
            price: 36_000.0,
            band: None,
        }];
        let atr = Some(1_786.0);
        let picked = check(
            &adjust("L03", "KEEP", "KEEP", &["KEEP"]),
            &scenario,
            &menu,
            atr,
            &cap(20),
        );
        assert!(!picked.valid);
        assert_eq!(picked.changed, vec!["entry"]);
        assert!(
            picked.failures.iter().all(|f| f.starts_with("X_ROOM")),
            "{:?}",
            picked.failures
        );
        assert!((picked.x_room_atr.expect("room") - 0.42).abs() < 0.005);
        let scenario_own = own(&scenario, &menu, atr, &cap(20));
        assert!(scenario_own.valid, "{scenario_own:?}");
        let demoted = demotion("FINAL", &picked, &scenario_own).expect("demoted");
        assert_eq!(
            (demoted.from, demoted.to, demoted.cause),
            ("FINAL", "WATCH", "AI_ADJUST_INVALID")
        );
        assert_eq!(demoted.failures, picked.failures);
        // The scenario's own numbers pass: a KEEP final stands; a WATCH or REJECT is never touched.
        assert_eq!(demotion("FINAL", &scenario_own, &scenario_own), None);
        assert_eq!(demotion("WATCH", &picked, &scenario_own), None);
        assert_eq!(demotion("REJECT", &picked, &scenario_own), None);
        // A failure the scenario already has is not the adjustment's: its own `E − X` under 1 ATR
        // (029460 · 499790 on 11-03) with only the stop or the targets picked stays FINAL.
        let tight = json!({"coordinates": {
            "entry": {"raw": 37150, "scale": 0}, "structure_floor": {"raw": 36000, "scale": 0},
            "stop": {"raw": 33900, "scale": 0}, "target": {"raw": 40000, "scale": 0}}});
        let tight_own = own(&tight, &menu, atr, &cap(20));
        assert!(!tight_own.valid);
        let stop_only = check(
            &adjust("KEEP", "KEEP", "L04", &["KEEP"]),
            &tight,
            &[MenuItem {
                id: "L04".to_owned(),
                kind: "SUPPORT_BAND",
                label: "지지".to_owned(),
                price: 34_000.0,
                band: None,
            }],
            atr,
            &cap(20),
        );
        assert!(!stop_only.valid);
        assert_eq!(demotion("FINAL", &stop_only, &tight_own), None);
        // A targets-only pick moves no traded price.
        let targets_only = AdjustCheck {
            changed: vec!["targets"],
            failures: vec!["ORDER: 목표 36000 이 진입 37150 이하".to_owned()],
            valid: false,
            ..scenario_own.clone()
        };
        assert_eq!(demotion("FINAL", &targets_only, &scenario_own), None);
    }
}
