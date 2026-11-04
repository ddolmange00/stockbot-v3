//! A package's rules in words (`ui.strategies.v1` `rules[]`): 찾는 자리 · 진입 · 손절 · 익절·관리 · 허용,
//! each said from the version's normalized IR and the rule the runner runs on it today — read from
//! the code, never from the package's toml comments (several disagree with the code; see the
//! module's tests). The words name only what the code does:
//!
//! | row | what decides it | code |
//! |---|---|---|
//! | 찾는 자리 | `discovery.policy_ref` → [`DiscoveryRule`]: its setup pairs (the page names them through the desk's term table) and the scenario's queue life; the momentum rule's ranking lists | `registry/policy.rs`, `composition/discovery.rs` |
//! | 진입 | on `SETUP_SCENARIO_FACTORY_V2` the playbook each pair trades ([`playbook::of_pair`] — its timing decides nothing there), on V1 the pair's timing kernel; the tranche pin (every entry but momentum's staged on `SWING_INVALIDATION_LADDER_V2`). The acceleration re-price (`[entry] accel_*`) is not said: no caller runs `composition/entry_accel.rs` | `plan.rs` `EntryKind`, `stock-features` `families/setup.rs`, `structure/setup_entry.rs`, `lifecycle/factory/v2.rs` |
//! | 손절 | the scenario factory and its variant (`X`), `hard_stop_cushion_atr` (`H = X − cushion × ATR`), the close-break buffer and bars, the width caps (the pair's, and 1.5 W1 ATR on the weekly-rule variants) | `lifecycle/factory.rs` · `factory/v2.rs`, `strategies/judge/exit.toml` x3 · x7 |
//! | 익절·관리 | the playbook management (`playbook_pm`): the TP1 third (a day lot's half), break-even after it, the swing trail, the strong-band verdicts, the pullback-low pyramid on the V2 tranche pin; a person's lot sells on its own lines | `strategies/judge/{tp1,pm,exit}.toml`, `playbook/{tp1,profile,pm}.rs` |
//! | 허용 | `entry.stock_grades`; the deploy's `runner.entry_grades` for a setup's score card; the AI final selection (a runner rule, not a package field) | `composition/plan.rs` `below_threshold` |
//!
//! A row the code paths here do not cover — a discovery rule, factory, timing or position grammar
//! this module does not say — is `text: null` with an `UNJUDGEABLE` reason naming it.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use stock_data::screen::setups::Timing;
use stock_strategy::ir::NormalizedStrategyIr;
use stock_strategy::lifecycle::{
    PRE_BREAKOUT_OFFSET_ATR_PPM, QUEUE_TTL_TRADING_DAYS, STOP_MAX_WEEKLY_ATR_PPM, ScenarioFactory,
    X_MIN_ROOM_ATR_PPM, weekly_stop_rule,
};
use stock_strategy::playbook::{self, Playbook, Variant, pm, profile, tp1};
use stock_strategy::policy_params::PositionPolicyParams;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};

use crate::composition::plan::EntryGrades;
use crate::surface_http::blank;

/// The rows, in the page's order.
pub const RULE_IDS: [(&str, &str); 5] = [
    ("FIND", "찾는 자리"),
    ("ENTRY", "진입"),
    ("STOP", "손절"),
    ("MANAGE", "익절·관리"),
    ("ADMIT", "허용"),
];

/// Where the rules are read from (an `UNJUDGEABLE` reason's input).
const IR: &str = "활성 패키지의 정규화 IR";

type Said = Result<String, Value>;

fn unsaid(what: impl Into<String>) -> Value {
    blank::unjudgeable(what, IR, "문장 규칙 없음")
}

// ── words of numbers ─────────────────────────────────────────────────────────

/// `ppm` (a millionth) as a plain number: `1_500_000` → `1.5`, `250_000` → `0.25`.
pub(super) fn unit(ppm: u32) -> String {
    let whole = ppm / 1_000_000;
    let frac = ppm % 1_000_000;
    if frac == 0 {
        return whole.to_string();
    }
    let digits = format!("{frac:06}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// `ppm` of a whole as a percent: `200_000` → `20`.
pub(super) fn percent_of_ppm(ppm: u32) -> String {
    unit(ppm.saturating_mul(100))
}

/// Basis points as a percent: `50` → `0.5`.
pub(super) fn percent_of_bps(bps: u32) -> String {
    unit(bps.saturating_mul(10_000))
}

/// `1/3` · `절반` of a sale's portion code.
fn portion(code: &str) -> &'static str {
    match code {
        "THIRD" => "1/3",
        "HALF" => "절반",
        _ => "일부",
    }
}

// ── what the package is ──────────────────────────────────────────────────────

/// Whether `ir` is the person's-order package: its guard never arms (`can_arm = "false"`).
pub(super) fn human(ir: &NormalizedStrategyIr) -> bool {
    ir.entry.can_arm.trim() == "false"
}

/// The discovery rule `ir` pins, if this build runs it.
fn rule_of(ir: &NormalizedStrategyIr) -> Option<DiscoveryRule> {
    ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of)
}

/// Whether the runner discovers for `ir` and builds its scenarios: a discovery rule this build
/// runs and a scenario factory with a producer (the runner's own condition,
/// `scenario::scenario_packages`).
pub(super) fn discovers(ir: &NormalizedStrategyIr) -> bool {
    rule_of(ir).is_some() && ScenarioFactory::of(ir).is_ok()
}

/// The `(setup code, timing code)` pairs `ir`'s rule discovers, in the rule's order.
pub fn setups(ir: &NormalizedStrategyIr) -> Vec<(&'static str, &'static str)> {
    rule_of(ir)
        .map(|rule| {
            rule.pairs()
                .iter()
                .map(|&(setup, timing)| (setup, timing.code()))
                .collect()
        })
        .unwrap_or_default()
}

/// The playbooks `ir`'s pairs trade, in the playbook table's order (`PB-MOM` for the momentum
/// rule, which has no pair).
fn playbooks(ir: &NormalizedStrategyIr) -> Vec<Playbook> {
    let Some(rule) = rule_of(ir) else {
        return Vec::new();
    };
    if rule.kind() == DiscoveryKind::IntradayMomentum {
        return vec![Playbook::Mom];
    }
    let found: BTreeSet<usize> = rule
        .pairs()
        .iter()
        .filter_map(|&(setup, timing)| playbook::of_pair(setup, timing))
        .filter_map(|pb| Playbook::ALL.iter().position(|p| *p == pb))
        .collect();
    found.into_iter().map(|i| Playbook::ALL[i]).collect()
}

/// The factory variants `ir`'s scenarios are drawn by (`SETUP_SCENARIO_FACTORY_V2` only).
fn variants(ir: &NormalizedStrategyIr) -> BTreeSet<Variant> {
    if !matches!(ScenarioFactory::of(ir), Ok(ScenarioFactory::SetupV2)) {
        return BTreeSet::new();
    }
    playbooks(ir)
        .into_iter()
        .filter_map(Playbook::variant)
        .collect()
}

/// Whether `ir`'s pairs hold the adverse-absorb pair (`F4` — always a day lot).
fn absorbs(ir: &NormalizedStrategyIr) -> bool {
    setups(ir)
        .iter()
        .any(|(setup, _)| *setup == profile::ADVERSE_ABSORB_PAIR)
}

// ── the rows ─────────────────────────────────────────────────────────────────

/// Every row of `ir` (`grades` = the deploy's card grades; `held` = a version held `NO_NEW`
/// beside its strategy's member — it finds and enters nothing, and its lots' `X` · `H` were fixed
/// at their entry), `[{id, label, text, blank_reason}]`.
pub fn rules(ir: &NormalizedStrategyIr, grades: &EntryGrades, held: bool) -> Value {
    let said: [Said; 5] = if held {
        [
            Ok("새 후보를 찾지 않는다 — 이 판으로 산 로트만 관리한다.".to_owned()),
            Ok("새 진입 없음 — 같은 전략의 지금 판이 새 진입을 한다.".to_owned()),
            stop(ir, true),
            manage(ir),
            Ok("새 진입이 없어 등급 · AI 관문을 지나지 않는다.".to_owned()),
        ]
    } else {
        [
            find(ir),
            entry(ir),
            stop(ir, false),
            manage(ir),
            admit(ir, grades),
        ]
    };
    Value::Array(
        RULE_IDS
            .iter()
            .zip(said)
            .map(|(&(id, label), said)| match said {
                Ok(text) => json!({"id": id, "label": label, "text": text}),
                Err(why) => json!({"id": id, "label": label, "text": null, "blank_reason": why}),
            })
            .collect(),
    )
}

/// 찾는 자리.
fn find(ir: &NormalizedStrategyIr) -> Said {
    if human(ir) {
        return Ok("러너가 찾지 않는다 — 사람이 낸 주문의 로트만 받는다.".to_owned());
    }
    let Some(rule) = rule_of(ir) else {
        return Err(unsaid(format!(
            "발견 규칙 {} 을 이 빌드가 돌리지 않음",
            ir.discovery
                .policy_ref
                .as_ref()
                .map_or_else(|| "없음".to_owned(), |pin| pin.id.clone())
        )));
    };
    match rule.kind() {
        DiscoveryKind::Setups => Ok(format!(
            "완료된 일봉에서 아래 셋업이 성립하면 종목·셋업마다 후보로 잡고, {QUEUE_TTL_TRADING_DAYS}거래일 안에 체결되지 않으면 시나리오를 닫는다."
        )),
        DiscoveryKind::IntradayMomentum => Ok(
            "수집기의 KRX 순위 목록에 오른 종목 중 러너 유니버스 하한을 넘는 종목을 그 세션의 후보로 잡고, 세션이 끝나면 체결되지 않은 시나리오를 닫는다."
                .to_owned(),
        ),
        DiscoveryKind::Breakout => Err(unsaid(format!(
            "발견 규칙 {} — 옛 돌파 검출기 규칙의 문장이 없음",
            rule.id()
        ))),
    }
}

/// How the runner enters one kind of scenario today (the entry trace, `plan.rs` `EntryKind`,
/// `stock-features` `families/setup.rs` `table_rule`, `stock-data` `structure/setup_entry.rs`): on
/// `SETUP_SCENARIO_FACTORY_V2` the pair's playbook decides — a resting `DAY` limit at `E` for
/// pullback · retest · reversal and the breakout's pre-breakout line, the scan's own trigger for
/// momentum; on `SETUP_SCENARIO_FACTORY_V1` (`PB-EVT`) the pair's timing kernel does. A timing
/// code alone decides nothing on V2 (a `T3` · `T5` · `T6` pullback pair rests at `E` as a `T4`
/// one does), so the words never follow the timing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Way {
    /// `PB-PULL` · `PB-RET` · `PB-REV`: a `DAY` limit at `E`, ahead of the open.
    Resting,
    /// `PB-BRK`: rests at the pre-breakout line inside the base, then at the pivot (`PB-BRK-PB`).
    PreBreakout,
    /// `PB-MOM`: the opening-range high or the VWAP reclaim, bought on the next close over it.
    Momentum,
    /// `PB-EVT` `T4`: a limit at `E` once the price comes within the band over it.
    EventLimit,
    /// `PB-EVT` `T6`: the first regular session after ready.
    EventFirstSession,
    /// `PB-EVT` `T1`: the opening range's breakout.
    EventOpenRange,
}

impl Way {
    const fn word(self) -> &'static str {
        match self {
            Way::Resting => "지정가 걸어두기",
            Way::PreBreakout => "돌파 직전 지정가",
            Way::Momentum => "장중 돌파 확인",
            Way::EventLimit => "진입선 근처 지정가",
            Way::EventFirstSession => "준비 뒤 첫 세션 지정가",
            Way::EventOpenRange => "개장 범위 돌파",
        }
    }
}

/// The ways `ir`'s scenarios are entered, in [`Way`] order, with the chase caps of the event and
/// momentum ways (bp of `E`); `Err` = a pair or factory this module does not say.
fn ways(ir: &NormalizedStrategyIr) -> Result<Vec<(Way, Option<u32>)>, Value> {
    let rule = rule_of(ir).ok_or_else(|| unsaid("이 판에 이 빌드가 돌리는 발견 규칙이 없음"))?;
    let factory = ScenarioFactory::of(ir)
        .map_err(|refusal| unsaid(format!("시나리오 공장이 없음 — {refusal:?}")))?;
    let archetype_cap = rule.entry_archetype().map(|a| a.cap_bp());
    let mut out: Vec<(Way, Option<u32>)> = Vec::new();
    let mut push = |way: Way, cap: Option<u32>| {
        if !out.iter().any(|(w, _)| *w == way) {
            out.push((way, cap));
        }
    };
    match (factory, rule.kind()) {
        (ScenarioFactory::SetupV2, DiscoveryKind::IntradayMomentum) => {
            push(Way::Momentum, archetype_cap);
        }
        (ScenarioFactory::SetupV2, DiscoveryKind::Setups) => {
            for &(setup, timing) in rule.pairs() {
                match playbook::of_pair(setup, timing) {
                    Some(Playbook::Pull | Playbook::Ret | Playbook::Rev) => {
                        push(Way::Resting, None);
                    }
                    Some(Playbook::Brk | Playbook::BrkPb) => push(Way::PreBreakout, None),
                    other => {
                        return Err(unsaid(format!(
                            "{setup} {} — 플레이북 {} 의 진입 문장이 없음",
                            timing.code(),
                            other.map_or("없음", Playbook::code)
                        )));
                    }
                }
            }
        }
        (ScenarioFactory::SetupV1, DiscoveryKind::Setups) => {
            for &(setup, timing) in rule.pairs() {
                let cap = stock_data::screen::setups::chase_cap_bp(setup).or(archetype_cap);
                match timing {
                    Timing::LimitAtLine => push(Way::EventLimit, None),
                    Timing::AtClose => push(Way::EventFirstSession, cap),
                    Timing::OpenRange => push(Way::EventOpenRange, cap),
                    other => {
                        return Err(unsaid(format!(
                            "{setup} {} — 시나리오 공장 V1 의 이 타이밍 진입 문장이 없음",
                            other.code()
                        )));
                    }
                }
            }
        }
        (factory, kind) => {
            return Err(unsaid(format!(
                "시나리오 공장 {} · 발견 규칙 {} 의 진입 문장이 없음",
                factory.id(),
                kind.code()
            )));
        }
    }
    out.sort_by_key(|(way, _)| *way);
    Ok(out)
}

/// 진입 한 마디(목록의 작은 글자): 그 판의 진입 방식.
pub fn entry_word(ir: &NormalizedStrategyIr) -> Said {
    if human(ir) {
        return Ok("사람 주문".to_owned());
    }
    Ok(ways(ir)?
        .iter()
        .map(|(way, _)| way.word())
        .collect::<Vec<_>>()
        .join(" · "))
}

/// `E × (1 + cap)` in words: `300` → `진입선 + 3%`.
fn chase(cap: Option<u32>) -> String {
    match cap {
        Some(bp) => format!("진입선 + {}%", percent_of_bps(bp)),
        None => "추격 상한".to_owned(),
    }
}

/// Nanoseconds in a minute (the entry kernels' windows are in nanoseconds).
const NS_PER_MINUTE: i64 = 60_000_000_000;

/// 진입.
fn entry(ir: &NormalizedStrategyIr) -> Said {
    if human(ir) {
        return Ok("러너는 진입하지 않는다 — 사람이 낸 주문 그대로 산다.".to_owned());
    }
    let ways = ways(ir)?;
    let mut out: Vec<String> = Vec::new();
    for (way, cap) in &ways {
        out.push(match way {
            Way::Resting => "진입선 E 에 그날 지정가를 장 시작 전에 걸고(시나리오가 새로 서거나 바뀌면 바로), 장 마감 1분 전에 거둬 다음 세션에 다시 건다.".to_owned(),
            Way::PreBreakout => format!(
                "돌파 전에는 베이스 안(피벗 − {} ATR)에 지정가를 걸어 두고, 일봉이 피벗 위로 마감하면 피벗에 다시 건다.",
                unit(PRE_BREAKOUT_OFFSET_ATR_PPM)
            ),
            Way::Momentum => format!(
                "1분봉이 개장 {}분 고가를 넘어 마감하거나 VWAP 를 되찾아 마감하면 그 값을 진입선으로 삼고, 다음 1분봉이 진입선 위로 마감하면 {} 까지 지정가로 산다.",
                stock_data::intraday_momentum::ORB_WIDTH_NS / NS_PER_MINUTE,
                chase(*cap)
            ),
            Way::EventLimit => format!(
                "가격이 진입선 + {}% 안으로 내려오면 진입선에 지정가를 건다.",
                percent_of_bps(
                    u32::try_from(stock_data::structure::setup_entry::T4_BAND_BP).unwrap_or(0)
                )
            ),
            Way::EventFirstSession => format!(
                "셋업이 준비된 뒤 첫 정규 세션에 {} 까지 지정가로 산다.",
                chase(*cap)
            ),
            Way::EventOpenRange => format!(
                "개장 {}–{}분 사이 1분봉이 개장 범위 고가와 진입선을 넘으면 {} 까지 지정가로 산다.",
                stock_data::structure::setup_entry::T1_RANGE_NS / NS_PER_MINUTE,
                stock_data::structure::setup_entry::T1_WINDOW_END_NS / NS_PER_MINUTE,
                chase(*cap)
            ),
        });
    }
    // Every entry of a package on the V2 tranche pin is staged — but a momentum entry, whose one
    // order is its trigger's limit (`plan.rs` `size_tiered` → `size_entry_half`, profile pairs
    // `size_profile_ladder`, both 2:1:1).
    let staged = weekly_stop_rule(ir) && ways.iter().any(|(w, _)| !matches!(w, Way::Momentum));
    if staged {
        out.push("첫 매수는 진입선에서 두 몫, 나머지 두 몫은 진입선 아래 지지 띠(없으면 ATR 간격)에 한 몫씩 두고 첫 체결 뒤 지정가로 건다 — 다 체결된 뒤 H 에 닿아도 손실은 1R 안이다.".to_owned());
    } else if ways.iter().any(|(w, _)| !matches!(w, Way::Momentum)) {
        out.push("나눠 사지 않고 한 번에 1R 로 산다.".to_owned());
    }
    Ok(out.join(" "))
}

/// 손절 (`held`: the lots' `X` · `H` were fixed at entry — said so, without the drawing rule and
/// the entry-time width caps, which were the rule of the day each lot entered).
fn stop(ir: &NormalizedStrategyIr, held: bool) -> Said {
    let params = stock_strategy::position_policy_params(ir)
        .map_err(|error| unsaid(format!("관리 정책을 읽지 못함 — {error}")))?;
    if human(ir) {
        return Ok(
            "장중 체결가가 사람이 정한 손절선에 닿으면 바로 판다. 사람이 무효선을 적었으면 장 마감 직전 체결가가 그 아래일 때 판다."
                .to_owned(),
        );
    }
    let Some(model) = params.invalidation_model() else {
        return Err(unsaid(
            "이 판의 관리 정책에 무효선 X · 손절선 H 모형이 없음",
        ));
    };
    let factory = ScenarioFactory::of(ir)
        .map_err(|refusal| unsaid(format!("시나리오 공장이 없음 — {refusal:?}")))?;
    let cushion = unit(model.hard_stop_cushion_atr_ppm());
    let buffer = percent_of_bps(model.invalidation_confirm_buffer_bps());
    let variants = variants(ir);
    let mom = variants.contains(&Variant::Mom);
    let mut out: Vec<String> = Vec::new();
    // X — how the scenario draws it (frozen on the lot at entry).
    if held {
        out.push("이 판 로트의 무효선 X 와 손절선 H 는 진입 때 정해 고정됐다.".to_owned());
    } else {
        match factory {
            ScenarioFactory::SetupV1 => out.push("무효선 X 는 셋업 자신의 무효선이다.".to_owned()),
            ScenarioFactory::SetupV2 => {
                let weekly = weekly_stop_rule(ir);
                let room = unit(X_MIN_ROOM_ATR_PPM);
                let mut lines: Vec<String> = Vec::new();
                if variants.iter().any(|v| {
                    matches!(
                        v,
                        Variant::Pull | Variant::Brk | Variant::BrkPb | Variant::Ret
                    )
                }) {
                    lines.push(if weekly {
                    format!(
                        "무효선 X 는 진입선 아래 가장 가까운 강한 지지 띠의 하단 − {buffer}% 로 잡고(강한 띠가 없으면 지지 띠 · 셋업 무효선 순), 진입선과 {room} ATR 이상 띄운다."
                    )
                } else {
                    format!(
                        "무효선 X 는 진입선과 셋업 무효선 사이 지지 띠의 하단 − {buffer}% 로 잡고(띠가 없으면 셋업의 무효선), 진입선과 {room} ATR 이상 띄운다."
                    )
                });
                }
                if variants.contains(&Variant::Rev) {
                    lines.push(format!(
                        "무효선 X 는 셋업 자신의 무효선으로, 진입선과 {room} ATR 이상 띄운다."
                    ));
                }
                if mom {
                    lines.push(format!(
                        "무효선 X 는 진입선 아래 마지막 3분봉 확정 저점(없으면 VWAP − {}%)이다.",
                        percent_of_bps(stock_data::intraday_momentum::MOM_VWAP_BUFFER_BP)
                    ));
                }
                if lines.is_empty() {
                    return Err(unsaid(
                        "이 판의 셋업이 시나리오 공장 V2 의 어느 변형에도 들지 않음",
                    ));
                }
                out.extend(lines);
            }
            other => {
                return Err(unsaid(format!(
                    "시나리오 공장 {} 의 손절 문장이 없음",
                    other.id()
                )));
            }
        }
    }
    let atr = if mom { "3분봉 ATR" } else { "일봉 ATR" };
    out.push(format!(
        "장중 체결가가 손절선 H(X 에서 {atr} {cushion}배 아래)에 닿으면 바로 판다."
    ));
    let bars = model.invalidation_confirm_bars();
    let close = if bars > 1 {
        format!(
            "장 마감 직전 체결가가 {bars}일 잇달아 X 보다 {buffer}% 넘게 아래면 로트 전체를 판다."
        )
    } else {
        format!("장 마감 직전 체결가가 X 보다 {buffer}% 넘게 아래면 로트 전체를 판다.")
    };
    // OVERHAUL-1103 O-27: the close break judged in some markets only (`[[scenario.invalidation]]
    // markets`, for the setups `markets_setups` names) — the others leave by the hard stop alone.
    let setups = ir.scenario.close_break_setups();
    let probe = setups.and_then(<[String]>::first).map(String::as_str);
    let judged: Vec<&str> = ["KR", "US"]
        .into_iter()
        .filter(|market| ir.scenario.judges_close_break(market, probe))
        .collect();
    let bound = setups
        .map(|setups| format!("{} 셋업의 ", setups.join("·")))
        .unwrap_or_default();
    out.push(match judged.as_slice() {
        ["KR", "US"] => close,
        [] => "무효선 X 종가 이탈로는 팔지 않는다(손절선만).".to_owned(),
        only => format!(
            "{} 로트만 — {close} 그 밖 시장의 {bound}로트는 X 종가 이탈로 팔지 않는다(무효선 없음 — 손절선만, X 는 다리 바닥으로만 남는다).",
            only.join("·")
        ),
    });
    if !held {
        out.push(width(ir, &params, factory, &variants));
    }
    Ok(out.join(" "))
}

/// The width sentence: the pair caps (the profile's on its pairs) and, on the weekly-rule
/// variants, 1.5 W1 ATR — a wider scenario is closed, its stop never tightened.
fn width(
    ir: &NormalizedStrategyIr,
    params: &PositionPolicyParams,
    factory: ScenarioFactory,
    variants: &BTreeSet<Variant>,
) -> String {
    let rule = rule_of(ir);
    let pairs: Vec<(&str, Timing)> = rule.map(|r| r.pairs().to_vec()).unwrap_or_default();
    let mut caps: BTreeSet<u32> = BTreeSet::new();
    // No pair (the momentum rule): the package's own cap.
    if pairs.is_empty()
        && let Some(model) = params.invalidation_model()
    {
        caps.insert(model.stop_width_cap_ppm());
    }
    for market in [
        stock_domain::market::MarketId::Kr,
        stock_domain::market::MarketId::Us,
    ] {
        for &(setup, timing) in &pairs {
            if let Some(cap) = params.stop_width_cap_ppm_for(setup, timing, market) {
                caps.insert(cap);
            }
        }
    }
    let cap = match (caps.first(), caps.last()) {
        (Some(lo), Some(hi)) if lo == hi => format!("{}%", percent_of_ppm(*lo)),
        (Some(lo), Some(hi)) => format!(
            "{}–{}%(분할 사다리 셋업이 넓음)",
            percent_of_ppm(*lo),
            percent_of_ppm(*hi)
        ),
        _ => "폭 상한".to_owned(),
    };
    let weekly = factory == ScenarioFactory::SetupV2
        && weekly_stop_rule(ir)
        && variants.iter().any(|v| {
            matches!(
                v,
                Variant::Pull | Variant::Brk | Variant::BrkPb | Variant::Ret
            )
        });
    if weekly {
        format!(
            "진입선에서 H 까지가 {cap} 또는 주봉 ATR {}배를 넘는 자리는 들어가지 않는다(손절을 좁히지 않음).",
            unit(STOP_MAX_WEEKLY_ATR_PPM)
        )
    } else {
        format!("진입선에서 H 까지가 {cap} 를 넘는 자리는 들어가지 않는다(손절을 좁히지 않음).")
    }
}

/// 익절·관리.
fn manage(ir: &NormalizedStrategyIr) -> Said {
    if human(ir) {
        return Ok(
            "자동 익절 · 불타기 없이 사람이 정한 손절 · 익절선으로 판다. 손절선은 올리기만 한다."
                .to_owned(),
        );
    }
    if !playbook::playbook_pm(ir) {
        return Err(unsaid(
            "플레이북 관리 밖의 판(옛 손절 사다리 관리) — 관리 문장이 없음",
        ));
    }
    let params = stock_strategy::position_policy_params(ir)
        .map_err(|error| unsaid(format!("관리 정책을 읽지 못함 — {error}")))?;
    let (strong_lo, strong_hi) = tp1::STRONG_WINDOW_PPM;
    let cap = tp1::FALLBACK_WINDOW_PPM.1;
    let tp1_line = format!(
        "첫 저항(진입선 위 {}–{} ATR 안의 저항 띠 · 직전 고점, 없으면 진입선 + {} ATR) 바로 아래",
        unit(strong_lo),
        unit(strong_hi),
        unit(cap)
    );
    let mut out: Vec<String> = Vec::new();
    if absorbs(ir) {
        // F4 is always a day lot (`profile_of`), whatever the grade.
        out.push(format!("단타로 관리한다 — {tp1_line}에서 절반을 판다."));
        out.push("강한 저항 띠에서 밀리면 로트 전체를 판다.".to_owned());
        out.push(format!(
            "전일 종가 · 평단 중 높은 값보다 일봉 ATR {}배 넘게 높게 마감하면 {} 을 판다.",
            unit(profile::DAY_SURGE_ATR_PPM),
            portion(profile::DAY_SURGE_PART)
        ));
    } else {
        out.push(format!("{tp1_line}에서 1/3 을 판다."));
        out.push(format!(
            "그 뒤 남은 수량의 손절을 평단 + 왕복 비용으로 올리고, 일봉 확정 저점 − {} ATR 과 최고 종가 − {} ATR 중 높은 선으로 따라 올린다.",
            unit(profile::SWING_TRAIL_CUSHION_ATR_PPM),
            unit(profile::SWING_CHANDELIER_ATR_PPM)
        ));
        out.push(
            "강한 저항 띠에서 밀리면 로트 전체를, 판정이 애매하면 절반을 판다(둘 다 평단 + 왕복 비용 위일 때)."
                .to_owned(),
        );
        if weekly_stop_rule(ir)
            && let PositionPolicyParams::Ladder(ladder) = &params
        {
            out.push(format!(
                "일봉 20일 지수이평이 50일 위에 있고 종가가 50일 위인 동안 눌림 저점이 확인되면 직전 매수의 {} 이하로 최대 {}번 더 사고, 손절을 그 저점 아래로 올린다.",
                ratio(ladder.pyramid_size_ratio_ppm()),
                pm::params(pm::PmVariant::Pull).max_adds
            ));
        }
        out.push(
            "첫 판정 때 종목 등급이 B·C 로 내려가 있으면 단타 규칙(첫 저항에서 절반)으로 관리한다."
                .to_owned(),
        );
    }
    if variants(ir).contains(&Variant::Mom) {
        out.push("첫 세션이 끝나면 손절을 그 세션의 구조 저점으로 올린다.".to_owned());
    }
    out.push("손절선은 올리기만 하고, 보유 기간으로 파는 규칙은 없다.".to_owned());
    Ok(out.join(" "))
}

/// A size ratio in words: `500_000` → `절반`, else the fraction.
fn ratio(ppm: u32) -> String {
    if ppm == 500_000 {
        "절반".to_owned()
    } else {
        format!("{}배", unit(ppm))
    }
}

/// 허용 — the planner's own chain (`plan.rs` `below_threshold`): a scored card (a
/// `SETUP_SCENARIO_FACTORY_V2` package — the planner's `graded`) passes the deploy's card grades,
/// the package's stock grades, then the AI final selection; a draft without a card (`PB-EVT` on
/// `SETUP_SCENARIO_FACTORY_V1`) passes the stock grades only (`cardless_stock_grade_refusal`).
fn admit(ir: &NormalizedStrategyIr, grades: &EntryGrades) -> Said {
    if human(ir) {
        return Ok("사람이 낸 주문만 받는다 — 러너의 등급 · AI 관문을 지나지 않는다.".to_owned());
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(codes) = ir.entry.stock_grades.as_ref().filter(|c| !c.is_empty()) {
        parts.push(format!("종목 등급 {}", codes.join("·")));
    }
    if ScenarioFactory::of(ir) == Ok(ScenarioFactory::SetupV2) {
        parts.push(format!("셋업 카드 등급 {}(배포 설정)", grades.spelled()));
        parts.push("AI 최종 후보(AI 판정이 없으면 규칙대로)".to_owned());
        // OVERHAUL-1103 O-18: the D3 filter, after the AI (`plan.rs` `d3_filter_refusal`).
        if let Some(markets) = ir
            .entry
            .d3_filter_markets
            .as_ref()
            .filter(|markets| !markets.is_empty())
        {
            parts.push(format!(
                "D3 거르개 통과({} D3 진입 — 3년 고점 대비 54.3 % 넘게 빠졌거나 최신 연간 영업이익 적자면 진입 없음, 모르는 쪽은 거르지 않음)",
                markets.join("·")
            ));
        }
        return Ok(format!("새 진입은 {}만 받는다.", parts.join(" · ")));
    }
    if parts.is_empty() {
        return Ok(
            "새 진입에 등급 관문이 없다 — 이 판은 종목 등급도 셋업 카드도 매기지 않는다."
                .to_owned(),
        );
    }
    Ok(format!(
        "새 진입은 {} 만 받는다 — 셋업 카드를 매기지 않는 판이라 카드 등급 · AI 관문은 지나지 않는다.",
        parts.join(" · ")
    ))
}
