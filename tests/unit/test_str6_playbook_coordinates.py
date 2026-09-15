"""STR-6 — 플레이북별 좌표 규칙(stop/target)과 사건 기반 판정 회귀.

커버:
  ① 좌표 규칙 테이블이 전 playbook 1행씩 — 스윙 7행 전수 완전성(구조 스톱 선언 + 진입 앵커 분리)
  ② 스윙 7행 stop/target 좌표 파리티: 플레이북 fixture 봉 → 기대 좌표(구조 레벨 - 0.4 ATR, ATR 하한은
     widen-only 하한일 뿐 구조를 대체하지 않는다)
  ③ S06/S07 회귀: 구조 기준선이 진입 앵커에서 분리됐고 ``structure_break_intraday`` 가 선언됐다
     (수정 전이면 import-time 가드가 터진다)
  ④ 사건 기반 판정 YES/WATCH/DISCARD — 3 DISCARD 사유 우선순위 · SKIPPED 는 DISCARD 아님
"""
from __future__ import annotations

import math

import pytest

from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.scenario.invalidation import (
    VERDICT_REASON_AWAITING_ZONE,
    VERDICT_REASON_GRADE_C,
    VERDICT_REASON_TTL,
    VERDICT_REASON_ZONE_REACHED,
    ConditionVerdict,
    InvalidationReport,
    InvalidationStatus,
    ScenarioVerdict,
    decide_scenario_verdict,
)
from stockbot.scenario.scenario_template import TARGET_POLICIES, TARGET_TRAIL
from stockbot.scenario.trade_plan import (
    _K_STOP_ATR,
    _K_STOP_MIN_ATR,
    FLOOR_SOURCE_BASE_LOW,
    FLOOR_SOURCE_DECLARED,
    FLOOR_SOURCE_DECLARED_DEEPER,
    FLOOR_SOURCE_DECLARED_TOO_DEEP,
    FLOOR_SOURCE_DEPTH_UNMEASURABLE,
    FLOOR_SOURCE_ZONE_LO,
    FLOOR_SOURCES,
    build_trade_plan,
    playbook_coordinate_rules,
    resolve_plan_stop_floor,
    resolve_structure_stop_floor,
)
from stockbot.shared.contracts.candidate_schema import (
    PLAYBOOKS,
    SCENARIO_STOP_FLOOR_SOURCES,
    KeyLevels,
)
from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams
from stockbot.strategies.strategy_spec import resolve_strategy
from stockbot.structure.level_map import select_pullback_support_zone, zone_entry_price

# STRATEGY.md §3-2b 가 유지하는 스윙 7행(단타 4행은 폐기 대상 = STR-3).
_SWING_PLAYBOOKS = frozenset({
    "SWING_BREAKOUT", "SWING_PULLBACK_BUY", "SWING_TREND_FOLLOW",
    "VALUE_PULLBACK_BUY", "WYCKOFF_SPRING", "EVENT_GAP_FILL", "EVENT_CONTINUATION",
})


# ── ① 테이블 전수·완전성 ────────────────────────────────────────────────────────
def test_rules_cover_every_playbook_exactly_once():
    rules = playbook_coordinate_rules()
    assert set(rules) == set(PLAYBOOKS)
    assert all(pb == rule.playbook for pb, rule in rules.items())


def test_swing_rows_are_exactly_the_seven_surviving_playbooks():
    rules = playbook_coordinate_rules()
    swing = {pb for pb, r in rules.items() if r.horizon == "SWING"}
    assert swing == _SWING_PLAYBOOKS


@pytest.mark.parametrize("playbook", sorted(_SWING_PLAYBOOKS))
def test_swing_playbook_stop_comes_from_structure_not_atr_alone(playbook: str):
    """STR-6 완전성: 구조 레벨 선언 + 그 기준선이 **진입 앵커와 분리**."""
    rule = playbook_coordinate_rules()[playbook]
    assert rule.stop_source is not None, f"{playbook}: tier-ATR only"
    assert rule.stop_anchor_separated is True, (
        f"{playbook}: stop floor collapses onto the entry anchor "
        f"(stop_source={rule.stop_source!r}, trigger={rule.entry_anchor_sources})"
    )
    # ATR 은 **하한(widen-only)** 으로만 남는다 — 구조 대체가 아니다.
    assert rule.stop_min_atr == _K_STOP_MIN_ATR
    assert rule.stop_buffer_atr == _K_STOP_ATR
    assert rule.target_policy in TARGET_POLICIES
    assert rule.invalidation, f"{playbook}: no invalidation vocabulary"


def test_no_day_horizon_rows_remain():
    """STR-3(2026-09-15): 단타 행은 삭제됐다 — 좌표 규칙표의 전 행이 SWING 지평이고 ATR 하한도
    하나(1.0)다(구 0.5 ATR 완화 하한 폐기)."""
    rules = playbook_coordinate_rules()
    assert rules, "좌표 규칙표가 비었다"
    assert {r.horizon for r in rules.values()} == {"SWING"}
    assert {r.stop_min_atr for r in rules.values()} == {_K_STOP_MIN_ATR}


def test_structure_backed_rows_carry_a_depth_cap():
    """대체 구조(base_low)를 쓰는 행은 '얼마나 깊은 구조까지 인정하나'를 명시한다."""
    for rule in playbook_coordinate_rules().values():
        if rule.stop_structure is None:
            assert rule.stop_structure_max_atr is None
        else:
            assert rule.stop_structure_max_atr is not None
            assert rule.stop_structure_max_atr > 0.0


# ── ③ S06/S07 회귀 ──────────────────────────────────────────────────────────────
@pytest.mark.parametrize("playbook", ["SWING_TREND_FOLLOW", "EVENT_GAP_FILL"])
def test_s06_s07_declare_substitute_structure_and_structure_break(playbook: str):
    """수정 전에는 stop_source('support') == 자기 트리거라 기준선이 진입 앵커였다."""
    spec = resolve_strategy(playbook)
    assert spec is not None
    assert spec.stop_source == "support"
    assert spec.stop_structure == "base_low"
    assert "structure_break_intraday" in spec.invalidation


# ── ② 좌표 파리티 (플레이북 fixture 봉 → 기대 좌표) ─────────────────────────────
_ATR = 1_000.0


def _levels(**over) -> KeyLevels:
    """멀티TF 레벨 fixture. 앵커 아래 confluence 존(주봉 지지 + 이평)을 둬 base_low 가 해소되게 한다."""
    base = {
        "resistance": 100_000.0,       # 돌파 트리거
        "prior_high": 99_000.0,
        "support": 95_000.0,           # 눌림/추세 트리거(급등봉 저가)
        "support_zone_hi": 95_000.0,
        "support_zone_lo": 94_000.0,   # 눌림 구조 스톱
        "weekly_support": 92_000.0,    # 앵커 아래 confluence(base_low 후보)
        "ma_support": 92_000.0,
        "prior_low": 90_000.0,
    }
    base.update(over)
    return KeyLevels(**base)


def _expected_stop(floor: float, entry: float, *, min_atr: float) -> float:
    """기대 스톱 = ``floor - 0.4 ATR`` → ATR 하한은 **넓히기만** → 호가 내림.

    이 식이 파리티의 본체다: ①구조 floor 가 출발점이고 ②버퍼가 적용되고 ③ATR 하한이 *대체*가
    아니라 *하한*(min 쪽으로만)이고 ④호가 격자에 내림으로 맞춘다. 넷 중 하나라도 코드에서
    바뀌면 이 값이 갈린다.
    """
    raw = floor - _K_STOP_ATR * _ATR
    widened = min(raw, entry - min_atr * _ATR)
    return float(round_to_kr_tick(widened, "down"))


@pytest.mark.parametrize(
    ("playbook", "expect_floor_source"),
    [
        ("SWING_BREAKOUT", FLOOR_SOURCE_BASE_LOW),
        ("EVENT_CONTINUATION", FLOOR_SOURCE_BASE_LOW),
        ("SWING_TREND_FOLLOW", FLOOR_SOURCE_BASE_LOW),
        ("EVENT_GAP_FILL", FLOOR_SOURCE_BASE_LOW),
        ("SWING_PULLBACK_BUY", FLOOR_SOURCE_DECLARED),
        ("VALUE_PULLBACK_BUY", FLOOR_SOURCE_DECLARED),
        ("WYCKOFF_SPRING", FLOOR_SOURCE_DECLARED),
    ],
)
def test_swing_stop_floor_provenance_matches_rule(playbook: str, expect_floor_source: str):
    """선언된 구조(support_zone_lo 계열)는 그대로, 앵커와 겹치는 셋업은 대체 구조로 해소된다."""
    spec = resolve_strategy(playbook)
    assert spec is not None
    kl = _levels()
    # 계획 진입 앵커 = 그 셋업의 트리거 체인 첫 유한 레벨(trade_plan 과 같은 규약).
    anchor = 100_000.0 if spec.archetype == "BREAKOUT" else 95_000.0
    floor, source = resolve_structure_stop_floor(
        spec, kl, entry_anchor=anchor, daily_atr=_ATR,
    )
    assert source == expect_floor_source
    assert floor is not None and 0.0 < floor < anchor


@pytest.mark.parametrize("playbook", ["SWING_BREAKOUT", "EVENT_CONTINUATION"])
def test_breakout_stop_starts_from_base_low_not_the_breakout_level(playbook: str):
    """돌파 파리티: 스톱의 출발점은 돌파 레벨(=진입 앵커)이 아니라 **그 아래 베이스 저점**이다."""
    kl = _levels()
    plan = build_trade_plan(playbook, kl, None, _ATR, price=99_500.0)
    assert plan.entry_anchor == 100_000.0
    floor, source = resolve_structure_stop_floor(
        resolve_strategy(playbook), kl, entry_anchor=100_000.0, daily_atr=_ATR,
    )
    assert source == FLOOR_SOURCE_BASE_LOW
    assert floor is not None and floor < 100_000.0     # 앵커와 분리된 구조
    assert plan.plan_stop == _expected_stop(floor, plan.entry_anchor, min_atr=_K_STOP_MIN_ATR)
    # 이 fixture 에선 구조가 ATR 하한보다 깊다 → 하한은 구속하지 않는다(구조가 스톱을 정했다).
    assert plan.plan_stop < plan.entry_anchor - _K_STOP_MIN_ATR * _ATR
    # 돌파 = open upside → 고정 목표 없음(trail).
    assert playbook_coordinate_rules()[playbook].target_policy == TARGET_TRAIL
    assert plan.target is None
    assert plan.gap_reason == "trail_mode"


@pytest.mark.parametrize(
    "playbook", ["SWING_PULLBACK_BUY", "VALUE_PULLBACK_BUY", "WYCKOFF_SPRING"],
)
def test_pullback_stop_uses_declared_zone_low_not_the_padded_support_zone(playbook: str):
    """눌림 파리티(STR-6 회귀): 스톱은 선언된 ``support_zone_lo`` - 0.4 ATR 에서 나온다.

    구 거동은 C4 가 고른 존 하단(= flat ``support`` ±0.125 ATR 패딩)을 floor 로 써서 스톱 거리가
    0.525 ATR 로 고정됐고 1.0 ATR 하한이 **항상** 구속했다 — 선언 구조가 좌표에서 빠진 상태.
    STR-3 근본 수리로 C4 tie-break 이 **패딩 전 hi** 를 보게 되면서 이 fixture 에선 C4 자체가
    선언 존(94,000~95,000)을 고르므로 floor provenance 는 ``pullback_zone_lo`` 다 — 값(94,000)은
    같고, ``resolve_plan_stop_floor`` 의 '깊은 쪽' 규칙은 두 값이 갈리는 fixture 에서 검증한다
    (아래 :func:`test_zone_low_wins_when_it_is_the_deeper_structure` 대칭 케이스).
    진입 앵커는 여전히 존이 소유한다(217590 사고 수리 보존).
    """
    kl = _levels()
    zone = select_pullback_support_zone(kl, None, price=95_200.0, daily_atr=_ATR)
    assert zone is not None
    plan = build_trade_plan(playbook, kl, None, _ATR, price=95_200.0)
    # 앵커 = 존이 정한다(변경 없음).
    assert plan.entry_anchor == pytest.approx(
        float(round_to_kr_tick(zone_entry_price(zone.hi, price=95_200.0), "nearest")),
    )
    floor, source = resolve_plan_stop_floor(
        resolve_strategy(playbook), kl,
        entry_anchor=plan.entry_anchor, daily_atr=_ATR, zone_floor=zone.lo,
    )
    # 이 fixture 의 provenance 는 **하나로 결정**된다(구 `in (...)` 이지선다는 두 분기를 모두
    # 통과시키는 거짓위안이었다): C4 가 선언 존(94,000~95,000)을 고르므로 zone.lo == 선언 구조라
    # `declared >= zone_floor` 분기 = ``pullback_zone_lo``. '깊은 쪽' 채택 분기는
    # :func:`test_declared_structure_deeper_than_zone_is_adopted` 가 따로 고정한다.
    assert source == FLOOR_SOURCE_ZONE_LO
    assert floor == 94_000.0          # 선언 구조가 좌표에 들어갔다(핵심 불변식)
    assert plan.plan_stop == _expected_stop(floor, plan.entry_anchor, min_atr=_K_STOP_MIN_ATR)
    # 구조가 ATR 하한보다 깊다 = 하한이 구조를 대체하지 않았다(STR-6 의 목표 상태).
    assert plan.plan_stop < plan.entry_anchor - _K_STOP_MIN_ATR * _ATR


def test_zone_low_wins_when_it_is_the_deeper_structure():
    """선언 구조가 존 하단보다 얕으면 존 하단이 floor — 항상 '선언 우선'이 아니라 **깊은 쪽**이다."""
    kl = _levels(support_zone_lo=94_990.0)
    zone = select_pullback_support_zone(kl, None, price=95_200.0, daily_atr=_ATR)
    assert zone is not None
    floor, source = resolve_plan_stop_floor(
        resolve_strategy("SWING_PULLBACK_BUY"), kl,
        entry_anchor=95_100.0, daily_atr=_ATR, zone_floor=zone.lo,
    )
    assert source == FLOOR_SOURCE_ZONE_LO
    assert floor == zone.lo


def test_declared_structure_deeper_than_zone_is_adopted():
    """선언 구조가 존 하단보다 깊고 깊이 상한 안이면 **선언 구조**가 floor(= declared_deeper_than_zone).

    ``test_zone_low_wins_when_it_is_the_deeper_structure`` 의 대칭 분기 — 둘을 각각 고정해야
    '깊은 쪽' 규칙이 실제로 양방향인지 알 수 있다.
    """
    kl = _levels()                         # 선언 support_zone_lo = 94,000
    floor, source = resolve_plan_stop_floor(
        resolve_strategy("SWING_PULLBACK_BUY"), kl,
        entry_anchor=95_100.0, daily_atr=_ATR, zone_floor=94_875.0,
    )
    assert source == FLOOR_SOURCE_DECLARED_DEEPER
    assert floor == 94_000.0


def test_executor_sizing_stop_equals_plan_stop_for_the_pullback_shape():
    """계획↔집행 파리티(STR-6 회귀): 집행부가 계획과 **같은 floor 함수·같은 zone 인자**를 쓴다.

    구 집행부(order_loop/observe_loop)는 ``resolve_structure_stop_floor`` 를 호출해 zone 하단을
    아예 보지 않았다 — 이 fixture 처럼 선언 구조(support_zone_lo 94,990)가 C4 가 실제로 고른 존
    하단(패딩된 flat support 존의 94,870)보다 **얕은** 형상에서 계획은 94,870, 집행은 94,990 을
    floor 로 써서 같은 시나리오가 두 stop/R/수량을 가졌다.
    """
    # 선언 존이 좁아(94,990~94,995) 패딩된 flat support 존(94,870~95,120)이 tie-break(max hi)을
    # 이기는 형상 — 선언 구조와 C4 존 하단이 갈린다.
    kl = _levels(support_zone_lo=94_990.0, support_zone_hi=94_995.0)
    zone = select_pullback_support_zone(kl, None, price=95_200.0, daily_atr=_ATR)
    assert zone is not None and zone.lo == 94_870.0
    plan = build_trade_plan("SWING_PULLBACK_BUY", kl, None, _ATR, price=95_200.0)
    assert plan.plan_stop is not None

    spec = resolve_strategy("SWING_PULLBACK_BUY")
    # 집행부가 하는 그대로: 계획 floor 함수 + watcher 가 운반한 존 하단(watch.support_floor).
    exec_floor, exec_source = resolve_plan_stop_floor(
        spec, kl, entry_anchor=plan.entry_anchor, daily_atr=_ATR, zone_floor=zone.lo,
    )
    assert exec_source == FLOOR_SOURCE_ZONE_LO and exec_floor == 94_870.0
    sizing = RiskSizer(SizingParams()).size_long(
        entry_price=plan.entry_anchor, atr=_ATR, account_equity=100_000_000.0,
        structure_stop=exec_floor,
    )
    assert sizing.sizable
    assert float(round_to_kr_tick(sizing.stop_loss, "down")) == plan.plan_stop

    # 구 경로(zone 무시)는 실제로 다른 값을 낸다 — 이 fixture 가 파리티를 실제로 태운다는 증거.
    stale_floor, _ = resolve_structure_stop_floor(
        spec, kl, entry_anchor=plan.entry_anchor, daily_atr=_ATR,
    )
    assert stale_floor == 94_990.0 and stale_floor != exec_floor


def test_declared_structure_beyond_depth_cap_keeps_the_zone_low():
    """선언 구조가 깊이 상한(3 ATR) 밖이면 채택하지 않고 존 하단을 유지한다(사유 각인)."""
    kl = _levels(support_zone_lo=80_000.0)
    floor, source = resolve_plan_stop_floor(
        resolve_strategy("SWING_PULLBACK_BUY"), kl,
        entry_anchor=95_100.0, daily_atr=_ATR, zone_floor=94_875.0,
    )
    assert source == FLOOR_SOURCE_DECLARED_TOO_DEEP
    assert floor == 94_875.0


def test_plan_stop_floor_without_zone_is_unchanged_from_structure_resolver():
    """돌파·리클레임·generic(zone_floor None) 경로는 기존 resolver 결과 그대로(거동 불변)."""
    kl = _levels()
    spec = resolve_strategy("SWING_BREAKOUT")
    assert resolve_plan_stop_floor(
        spec, kl, entry_anchor=100_000.0, daily_atr=_ATR, zone_floor=None,
    ) == resolve_structure_stop_floor(spec, kl, entry_anchor=100_000.0, daily_atr=_ATR)


def test_deep_structure_beyond_cap_falls_back_to_declared_source_with_reason():
    """상한(ATR 배수) 밖 구조는 '베이스'가 아니므로 채택하지 않고 사유를 남긴다(날조 금지)."""
    # 앵커(100,000) 아래 3 ATR 안에 존이 없는 fixture — 최근접 존이 95,000대(= 5 ATR 깊이).
    kl = KeyLevels(
        resistance=100_000.0, support=95_000.0, support_zone_hi=95_000.0,
        support_zone_lo=94_000.0,
    )
    floor, source = resolve_structure_stop_floor(
        resolve_strategy("SWING_BREAKOUT"), kl, entry_anchor=100_000.0, daily_atr=_ATR,
    )
    assert source == "base_low_too_deep"
    assert floor == 100_000.0  # 선언된 stop_source(resistance) 로 복귀


def test_base_low_absent_is_reported_not_fabricated():
    """앵커 아래 구조가 **전무**하면 선언값으로 돌아가고 그 사실이 provenance 에 남는다."""
    kl = KeyLevels(resistance=100_000.0)
    floor, source = resolve_structure_stop_floor(
        resolve_strategy("SWING_BREAKOUT"), kl, entry_anchor=100_000.0, daily_atr=_ATR,
    )
    assert source == "base_low_absent"
    assert floor == 100_000.0


def test_rule_fields_are_all_present_and_finite():
    for rule in playbook_coordinate_rules().values():
        assert math.isfinite(rule.stop_buffer_atr) and rule.stop_buffer_atr > 0
        assert math.isfinite(rule.stop_min_atr) and rule.stop_min_atr > 0
        assert math.isfinite(rule.rr_floor) and rule.rr_floor > 0
        assert rule.template_id and rule.template_family
        assert rule.archetype in ("breakout", "reclaim", "pullback")


# ── ④ 사건 기반 판정 ────────────────────────────────────────────────────────────
def _report(*pairs: tuple[str, InvalidationStatus]) -> InvalidationReport:
    return InvalidationReport(
        verdicts=tuple(ConditionVerdict(c, st, "r") for c, st in pairs),
    )


def test_verdict_discard_reasons_and_priority():
    fired = _report(("structure_break_intraday", InvalidationStatus.INVALIDATED))
    # 무효화가 TTL·등급보다 앞 — "왜 사라졌나"에 더 많은 정보를 담은 쪽이 사유로 남는다.
    assert decide_scenario_verdict(fired, reached_zone=True, expired=True, grade="C") == (
        ScenarioVerdict.DISCARD, "structure_break_intraday",
    )
    clean = _report(("rvol_collapse", InvalidationStatus.NOT_INVALIDATED))
    assert decide_scenario_verdict(clean, reached_zone=True, expired=True) == (
        ScenarioVerdict.DISCARD, VERDICT_REASON_TTL,
    )
    assert decide_scenario_verdict(clean, reached_zone=True, expired=False, grade="C") == (
        ScenarioVerdict.DISCARD, VERDICT_REASON_GRADE_C,
    )


def test_verdict_yes_and_watch():
    clean = _report(("rvol_collapse", InvalidationStatus.NOT_INVALIDATED))
    assert decide_scenario_verdict(clean, reached_zone=True, expired=False, grade="A") == (
        ScenarioVerdict.YES, VERDICT_REASON_ZONE_REACHED,
    )
    assert decide_scenario_verdict(clean, reached_zone=False, expired=False, grade="B") == (
        ScenarioVerdict.WATCH, VERDICT_REASON_AWAITING_ZONE,
    )


def test_skipped_tokens_never_discard():
    """데이터 부재로 시나리오를 지우면 생산자 장애일마다 감시가 조용히 사라진다(원칙 D)."""
    skipped = _report(
        ("rvol_collapse", InvalidationStatus.SKIPPED),
        ("structure_break_intraday", InvalidationStatus.SKIPPED),
    )
    assert decide_scenario_verdict(skipped, reached_zone=False, expired=False) == (
        ScenarioVerdict.WATCH, VERDICT_REASON_AWAITING_ZONE,
    )


def test_verdict_without_report_does_not_treat_unevaluated_as_clean():
    """report=None = 무효화 축 **미판정**. TTL/등급/도달만 보고, '무효 아님'으로 바꾸지 않는다."""
    assert decide_scenario_verdict(None, reached_zone=False, expired=True)[1] == (
        VERDICT_REASON_TTL
    )
    assert decide_scenario_verdict(None, reached_zone=False, expired=False) == (
        ScenarioVerdict.WATCH, VERDICT_REASON_AWAITING_ZONE,
    )


# ── ⑤ floor provenance 각인 (측정 2-arm 키) ─────────────────────────────────────
def test_plan_carries_its_stop_floor_provenance():
    """구 코드는 ``_floor_source`` 를 지역변수로 버렸다 — 스톱이 '선언 구조'에서 왔는지 '존 하단'
    에서 왔는지를 사후에 나눠 볼 수 없었다(코호트 2-arm 불가)."""
    kl = _levels()
    assert build_trade_plan(
        "SWING_PULLBACK_BUY", kl, None, _ATR, price=95_200.0,
    ).stop_floor_source == FLOOR_SOURCE_ZONE_LO
    assert build_trade_plan(
        "SWING_BREAKOUT", kl, None, _ATR, price=99_500.0,
    ).stop_floor_source == FLOOR_SOURCE_BASE_LOW
    # 어휘는 계약 화이트리스트와 1:1(드리프트 시 import-time fail-loud).
    assert FLOOR_SOURCES == SCENARIO_STOP_FLOOR_SOURCES


def test_unmeasurable_depth_is_not_labelled_too_deep():
    """앵커/ATR 부재 = '못 쟀다'이지 '너무 깊다'가 아니다 — 두 사유를 섞으면 깊이-캡 측정이 오염된다."""
    kl = _levels()
    floor, source = resolve_plan_stop_floor(
        resolve_strategy("SWING_PULLBACK_BUY"), kl,
        entry_anchor=None, daily_atr=None, zone_floor=94_875.0,
    )
    assert source == FLOOR_SOURCE_DEPTH_UNMEASURABLE
    assert floor == 94_875.0      # 보수: 존 하단 유지(선언 구조를 무검증 채택하지 않는다)
