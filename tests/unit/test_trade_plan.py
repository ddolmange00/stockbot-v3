"""TradePlan (trade.strategy.trade_plan) — L1 진입 기하 단일 소스 검증 (flow/13 R3-S1).

핵심 게이트 = 스캐너 산출 scenario_* byte-identical. build_trade_plan(prefer_stop_source=False)이
thesis_classifier.derive_scenario(=기존 스캐너 경로)와 **모든** playbook x 레벨 유/무에서 동일해야 한다
(계산 위치만 이동·값 불변). 트레이더 경로(prefer_stop_source=True)의 D0 구조 스톱 우선도 별도 핀.
"""
from __future__ import annotations

import itertools

import pytest

from stockbot.scenario.scenario_template import (
    TARGET_MEASURED_MOVE_CAPPED,
    TARGET_NEAREST,
    TARGET_OPPOSITE_BAND,
    TARGET_SESSION,
    TARGET_TRAIL,
    resolve_scenario_template,
)
from stockbot.scenario.thesis_classifier import derive_scenario
from stockbot.scenario.trade_plan import (
    TradePlan,
    _finish_plan,
    _measured_move_capped_target,
    _opposite_band_target,
    _recent_leg_height,
    _resolve_scenario_target,
    _scenario_target,
    build_trade_plan,
    resolve_target_policy,
)
from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.strategies.strategy_spec import resolve_strategy

# 9 playbook (StrategySpec 레지스트리 전량 · _SCENARIO_GEOMETRY 키와 동일).
_PLAYBOOKS = (
    "INTRADAY_ORB",
    "INTRADAY_VWAP_RECLAIM",
    "INTRADAY_PULLBACK_RETEST",
    "SWING_PULLBACK_BUY",
    "SWING_BREAKOUT",
    "INTRADAY_MOMENTUM_CHASE",
    "SWING_TREND_FOLLOW",
    "EVENT_GAP_FILL",
    "EVENT_CONTINUATION",
)

# 각 archetype 이 소비하는 진입/스톱/목표 레벨을 모두 채운 "레벨 있음" 후보. 값은 임의 양수(정렬만 의미).
_KL_PRESENT = KeyLevels(
    orb_high=81000.0,
    orb_low=79000.0,
    resistance=80000.0,
    resistance_zone_lo=82000.0,
    resistance_zone_hi=85000.0,
    prior_high=88000.0,
    supply_zone_lo=86000.0,
    support=74000.0,
    support_zone_lo=72000.0,
    support_zone_hi=75000.0,
    premarket_low=73000.0,
    vwap=78000.0,
    limit_up_price=95000.0,
)
_KL_ABSENT = KeyLevels()  # 레벨 전무 → 진입 앵커 부재 → 전 시나리오 None


@pytest.mark.parametrize("playbook", _PLAYBOOKS)
@pytest.mark.parametrize("kl", [_KL_PRESENT, _KL_ABSENT], ids=["levels_present", "levels_absent"])
@pytest.mark.parametrize("atr", [2000.0, None], ids=["atr", "no_atr"])
def test_build_trade_plan_scanner_path_equals_derive_scenario(playbook, kl, atr):
    """스캐너 경로(prefer_stop_source=False)가 기존 derive_scenario 와 byte-identical(값·None 전부)."""
    plan = build_trade_plan(playbook, kl, None, atr)
    entry, stop, target, rr, basis, gap = derive_scenario(playbook, kl, None, atr)
    assert isinstance(plan, TradePlan)
    assert plan.entry_anchor == entry
    assert plan.plan_stop == stop
    assert plan.target == target
    assert plan.rr == rr
    assert plan.basis == basis
    assert plan.gap_reason == gap


def test_scanner_scenario_stop_prefers_intraday_for_daytrade_daily_scale():
    """F2②(표시 파리티): 단타(eod_flatten)xdaily-scale 후보의 표시 scenario_stop 이 executor
    (resolve_stop_source_level)와 동일하게 진입 TF intraday_swing_low(daily 보다 타이트)를 반영."""
    from stockbot.strategies.strategy_spec import resolve_stop_source_level, resolve_strategy

    # S03d_pullback_day: PULLBACK · stop_source=support_zone_lo(daily-scale) · eod_flatten=True.
    base = {"support": 30500.0, "support_zone_lo": 30000.0, "support_zone_hi": 31000.0,
            "resistance": 34000.0}
    kl_daily = KeyLevels(**base)                                  # intraday 부재
    kl_intraday = KeyLevels(**base, intraday_swing_low=30600.0)   # 진입 TF 타이트 구조
    atr = 400.0
    plan_daily = build_trade_plan("INTRADAY_PULLBACK_RETEST", kl_daily, None, atr)
    plan_intraday = build_trade_plan("INTRADAY_PULLBACK_RETEST", kl_intraday, None, atr)
    assert plan_daily.plan_stop is not None and plan_intraday.plan_stop is not None
    # intraday_swing_low(30600) > support_zone_lo(30000) → 롱 스탑 더 타이트(=더 높음).
    assert plan_intraday.plan_stop > plan_daily.plan_stop
    # executor 파리티: 표시 floor 소스 == resolve_stop_source_level(단타xdaily-scale=intraday).
    spec = resolve_strategy("INTRADAY_PULLBACK_RETEST")
    assert resolve_stop_source_level(spec, kl_intraday) == 30600.0
    assert 0.0 < plan_intraday.plan_stop < plan_intraday.entry_anchor
    # derive_scenario(스캐너 어댑터)도 동일 반영(단일 소스).
    assert derive_scenario("INTRADAY_PULLBACK_RETEST", kl_intraday, None, atr)[1] == plan_intraday.plan_stop


def test_scanner_scenario_stop_unchanged_for_swing_even_with_intraday():
    """스윙(eod_flatten=False)은 진입 TF=일봉 → intraday override 미발동(byte-identical)."""
    base = {"support": 30500.0, "support_zone_lo": 30000.0, "support_zone_hi": 31000.0,
            "resistance": 34000.0}
    plan_with = build_trade_plan(
        "SWING_PULLBACK_BUY", KeyLevels(**base, intraday_swing_low=30600.0), None, 400.0)
    plan_without = build_trade_plan("SWING_PULLBACK_BUY", KeyLevels(**base), None, 400.0)
    assert plan_with.plan_stop == plan_without.plan_stop


def test_scanner_scenario_stop_unchanged_for_daytrade_non_daily_scale_source():
    """단타라도 stop_source 가 진입 TF-native(orb_low)면 override 미발동(각 전략 논지 보존)."""
    base = {"orb_high": 81000.0, "orb_low": 79000.0, "support": 74000.0, "support_zone_lo": 72000.0,
            "support_zone_hi": 75000.0, "resistance": 80000.0, "prior_high": 88000.0}
    plan_with = build_trade_plan(
        "INTRADAY_ORB", KeyLevels(**base, intraday_swing_low=78000.0), None, 2000.0)
    plan_without = build_trade_plan("INTRADAY_ORB", KeyLevels(**base), None, 2000.0)
    assert plan_with.plan_stop == plan_without.plan_stop


def test_build_trade_plan_with_paired_levels_equals_derive_scenario():
    """paired(playbook_levels) 우선 경로도 동등 — flat 보다 paired 레벨이 진입가를 이긴다."""
    flat = KeyLevels(resistance=80000.0, prior_high=90000.0)
    paired = KeyLevels(resistance=81000.0, prior_high=90000.0)
    plan = build_trade_plan("SWING_BREAKOUT", flat, paired, 2000.0)
    entry, stop, target, rr, basis, gap = derive_scenario("SWING_BREAKOUT", flat, paired, 2000.0)
    assert (plan.entry_anchor, plan.plan_stop, plan.target, plan.rr, plan.basis, plan.gap_reason) == (
        entry, stop, target, rr, basis, gap,
    )
    assert plan.entry_anchor == 81000.0  # paired 우선


def test_build_trade_plan_pullback_zone_override_equals_derive_scenario():
    """PULLBACK zone override 경로(앵커=zone_hi·stop floor=zone_lo)도 동등."""
    kl = KeyLevels(support=30500.0, support_zone_lo=30000.0, support_zone_hi=31000.0,
                   resistance=34000.0)
    plan = build_trade_plan("SWING_PULLBACK_BUY", kl, None, 400.0)
    entry, stop, target, rr, basis, gap = derive_scenario("SWING_PULLBACK_BUY", kl, None, 400.0)
    assert (plan.entry_anchor, plan.plan_stop, plan.target, plan.rr, plan.basis, plan.gap_reason) == (
        entry, stop, target, rr, basis, gap,
    )


def test_paired_pullback_support_uses_its_paired_zone_authority():
    flat = KeyLevels(
        support=28000.0,
        support_zone_lo=27500.0,
        support_zone_hi=28500.0,
        resistance=34000.0,
    )
    paired = KeyLevels(
        support=30500.0,
        support_zone_lo=30000.0,
        support_zone_hi=31000.0,
        resistance=34000.0,
    )

    plan = build_trade_plan("SWING_PULLBACK_BUY", flat, paired, 400.0)

    assert plan.entry_anchor == 31000.0
    assert plan.plan_stop is not None and plan.plan_stop < 30000.0


def test_pullback_uses_nearest_level_map_zone_instead_of_remote_raw_support():
    kl = KeyLevels(
        support=340_000.0,
        ma_support=572_691.0,
        resistance=661_000.0,
    )

    plan = build_trade_plan(
        "SWING_PULLBACK_BUY", kl, None, 20_000.0, price=592_000.0,
    )

    assert plan.entry_anchor == 575_000.0
    assert plan.plan_stop is not None and 550_000.0 < plan.plan_stop < plan.entry_anchor
    assert plan.gap_reason != "entry_unreachable"


def test_unmapped_playbook_returns_all_none_plan():
    plan = build_trade_plan("NOT_A_PLAYBOOK", _KL_PRESENT, None, 2000.0)
    # SL4: archetype 없음 ∧ price 미제공 → 값 전 None + gap_reason 정직 스탬프(honest-None).
    assert plan == TradePlan(None, None, None, None, None, gap_reason="no_setup_no_price")


# ── 트레이더 경로: D0 구조 스톱 우선(prefer_stop_source=True) — 스캐너 값은 불변 ──────────────
def test_scanner_and_trader_stop_both_use_strategy_stop_source():
    """owner 2026-07-15: 시나리오 stop 표시-실행 이원화 해소. 스캐너·트레이더 경로 **둘 다** 전략별
    stop_source(S01_orb=orb_low)로 손절을 산출 → 동일(구: 스캐너만 support 폴백 → 이원화·R:R 왜곡).
    naked 방지는 실행 stop 이 아니라 order_loop resolve_stop_source_level 이 별도 담당(scenario_stop 은
    watcher R:R chase 게이트 + 표시 소비 — safety-audit 확정)."""
    spec = resolve_strategy("INTRADAY_ORB")
    assert spec is not None and spec.stop_source == "orb_low"
    kl = KeyLevels(orb_high=81000.0, orb_low=79000.0, support=74000.0, prior_high=90000.0)
    atr = 2000.0

    scanner = build_trade_plan("INTRADAY_ORB", kl, None, atr, prefer_stop_source=False)
    trader = build_trade_plan("INTRADAY_ORB", kl, None, atr, spec=spec, prefer_stop_source=True)

    assert trader.entry_anchor == scanner.entry_anchor
    assert trader.target == scanner.target
    assert trader.basis == scanner.basis
    # 두 경로 동일: orb_low(79000) - 0.4*2000 = 78200 (구 스캐너 support 폴백 73200 폐지).
    assert scanner.plan_stop == trader.plan_stop == 78200.0


def test_prefer_stop_source_falls_back_when_stop_source_level_absent():
    """S0D Phase0 P0-1 후 전 전략이 stop_source 를 가지므로, 폴백은 stop_source **레벨 부재** 시 발생.
    S06_trend_follow(stop_source=support)에서 kl 에 support 가 없으면 resolve_stop_source_level→None →
    prefer_stop_source=True 여도 스캐너와 동일 폴백(support_zone_lo/support nearest)."""
    spec = resolve_strategy("SWING_TREND_FOLLOW")
    assert spec is not None and spec.stop_source == "support"
    # support(=stop_source 레벨) 부재 → 폴백. support_zone_lo 를 진입 앵커·폴백 floor 로 둔다.
    kl = KeyLevels(support_zone_lo=74000.0, support_zone_hi=75000.0)
    scanner = build_trade_plan("SWING_TREND_FOLLOW", kl, None, 2000.0, prefer_stop_source=False)
    trader = build_trade_plan("SWING_TREND_FOLLOW", kl, None, 2000.0, spec=spec, prefer_stop_source=True)
    assert scanner.plan_stop == trader.plan_stop  # D0 레벨 부재 → 폴백 동일


# ─────────────────────────────────────── R3-S2 D3: build_ladder_plan (사다리 조립·위임)
def test_build_ladder_plan_two_leg_60_40() -> None:
    from stockbot.scenario.trade_plan import build_ladder_plan
    plan = build_ladder_plan(
        plan_id="p1", symbol="005930", zone_hi=75000.0, zone_lo=72000.0, daily_atr=2000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0, account_equity=10_000_000.0,
        created_at_utc="2026-07-03T01:00:00+00:00", weights=(60.0, 40.0),
    )
    assert plan is not None
    prices = [leg.trigger_price for leg in plan.legs]
    qtys = [leg.qty for leg in plan.legs]
    assert prices == [75000.0, 72000.0]              # leg1=zone_hi·leg2=zone_lo(내림차순)
    assert all(a >= b for a, b in itertools.pairwise(qtys))  # 비증가(60/40)
    assert plan.plan_stop == 72000.0 - 0.4 * 2000.0  # zone_lo - buffer*ATR
    assert plan.plan_stop < prices[-1]               # plan_stop < 모든 leg
    assert plan.total_risk_krw() <= 100_000.0 + 1e-6  # 1R budget


def test_build_ladder_plan_none_on_degenerate_zone() -> None:
    from stockbot.scenario.trade_plan import build_ladder_plan
    common = {
        "plan_id": "p", "symbol": "s", "daily_atr": 2000.0, "structure_buffer_atr": 0.4,
        "total_risk_budget_krw": 100_000.0, "account_equity": 1e7,
        "created_at_utc": "t", "weights": (60.0, 40.0),
    }
    assert build_ladder_plan(zone_hi=72000.0, zone_lo=75000.0, **common) is None  # inverted
    assert build_ladder_plan(zone_hi=73000.0, zone_lo=73000.0, **common) is None  # equal
    assert build_ladder_plan(zone_hi=None, zone_lo=72000.0, **common) is None     # no hi
    assert build_ladder_plan(zone_hi=75000.0, zone_lo=None, **common) is None     # no lo


def test_build_ladder_plan_none_without_atr() -> None:
    from stockbot.scenario.trade_plan import build_ladder_plan
    assert build_ladder_plan(
        plan_id="p", symbol="s", zone_hi=75000.0, zone_lo=72000.0, daily_atr=None,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0, account_equity=1e7,
        created_at_utc="t", weights=(60.0, 40.0),
    ) is None


def test_t1_entry_at_resistance_now_gets_target_audit_axis3_reversal():
    """T-1 재설계(감사 축3 반례 역전): 이전엔 진입앵커==저항인 셋업의 target 을 같은 저항 소스에서
    'entry 초과 최솟값'으로 찾아 entry 바로 위에서 잡히거나 None(19/24 rr<1). 이제 build_level_map(L-6)
    으로 전 소스를 병합하고 진입앵커 자기참조(entry+eps 이하 존)를 배제 → **분리된 상위 저항**이 target 이
    된다. entry=지지 zone_hi 10000·ATR 100(tol 50·eps 25)·상위 저항 존 10500(별 zone) → target 10500·rr>1."""
    from stockbot.scenario.trade_plan import build_trade_plan
    from stockbot.shared.contracts.candidate_schema import KeyLevels

    kl = KeyLevels(support=9800.0, support_zone_lo=9600.0, support_zone_hi=10000.0,
                   resistance=10500.0)  # zone override: entry=zone_hi 10000·stop floor=zone_lo 9600
    plan = build_trade_plan("SWING_PULLBACK_BUY", kl, None, 100.0)
    assert plan.entry_anchor == 10000.0
    # W3-2: 상위 저항 10500 점 레벨이 존폭 하한(0.25x100=25)으로 밴드화 → lo=10500-12.5=10487.5 →
    # tick-down 10480. 목표는 존 하단(보수)이라 10500→10480 하향 = R:R 과대표시 차단(안전). rr 여전히 >1
    # (480/440≈1.09) 이라 T-1 재설계 계약(분리 상위 저항이 target·rr>1)은 보존.
    assert plan.target == 10480.0        # 분리 상위 저항 존 하단(자기참조 배제 후 생존·밴드화 보수)
    assert plan.rr is not None and plan.rr > 1.0  # 이전 결함(target None/rr<1) 역전


def test_t1_trail_mode_when_no_level_above_entry():
    """T-1 트레일 모드(honest None): entry+eps 위에 아무 레벨 존도 없음(신고가·저항 부재) → target=None.
    이제 결함이 아니라 '위에 저항 없음 = let winners run' 의 정직한 표현(§3-5 트레일 대체·docstring 명시)."""
    from stockbot.scenario.trade_plan import build_trade_plan
    from stockbot.shared.contracts.candidate_schema import KeyLevels

    # 지지만 있고 진입 위 저항 소스 전무 → 레벨 맵에 entry 위 존 0 → target None(트레일).
    kl = KeyLevels(support=9800.0, support_zone_lo=9600.0, support_zone_hi=10000.0)
    plan = build_trade_plan("SWING_PULLBACK_BUY", kl, None, 100.0)
    assert plan.entry_anchor == 10000.0
    assert plan.target is None           # 트레일 모드 = honest None(결함 아님)
    assert plan.rr is None               # target 부재 → rr 산출 불가(honest)


def test_t1_target_clamped_to_hard_ceiling():
    """T-1 상한가 클램프: entry 위 존이 상한가(hard_ceiling) 위면 도달 불가 → 상한가로 클램프(down 정렬).
    limit_up_price 는 zone 아닌 hard_ceiling 으로 소비(L-6 계약)."""
    from stockbot.scenario.trade_plan import build_trade_plan
    from stockbot.shared.contracts.candidate_schema import KeyLevels

    # entry 10000·상위 저항 12000(상한가 11000 위) → target 11000 으로 클램프.
    kl = KeyLevels(support=9800.0, support_zone_lo=9600.0, support_zone_hi=10000.0,
                   resistance=12000.0, limit_up_price=11000.0)
    plan = build_trade_plan("SWING_PULLBACK_BUY", kl, None, 100.0)
    assert plan.entry_anchor == 10000.0
    assert plan.target == 11000.0        # 상한가 클램프(12000 → 11000)


def test_t1_rr_never_exactly_zero_across_sweep():
    """round-to-0.0 rr 가드 유지(2026-07-06 16:10 사고 방어심층): 다양한 기하에서 rr 이 정확히 0.0 인
    경우는 없어야 한다(계약 위반 — schema positive-finite 가 파일-전체 write 를 죽였던 기전). rr<=0.0 은
    honest None 으로 강등된다(같은 함수의 raw_stop<=0 가드와 동일 계급)."""
    from stockbot.scenario.trade_plan import build_trade_plan
    from stockbot.shared.contracts.candidate_schema import KeyLevels

    for atr in (10.0, 100.0, 1000.0, 8000.0):
        for res in (10010.0, 10500.0, 15000.0):
            kl = KeyLevels(support=9800.0, support_zone_lo=9600.0, support_zone_hi=10000.0,
                           resistance=res)
            plan = build_trade_plan("SWING_PULLBACK_BUY", kl, None, atr)
            assert plan.rr != 0.0  # 0.0 절대 불가(None 이거나 >0)


# ─────────────────────────── W2-S2: gross RR<1 기하 결격 강등 (rr_below_floor) ──────────────────
# 분기표(원칙 H): {RR<1 / =1(경계) / >1} x {trail 면제 / nearest / mm_capped / opposite_band} x
# {target None / stop None}. 좌표는 유지하되 gross RR<1 이면 gap_reason=rr_below_floor 스탬프.
def test_w2s2_rr_below_floor_stamps_gap_reason_keeps_coords():
    """gross RR<1 → 좌표 전부 유지(entry/stop/target/rr) + gap_reason=rr_below_floor(큐 미적재 유도)."""
    # entry 10000·floor 9600·ATR 100 → stop 9560(risk 440). resistance 10200 → target 10180·RR 0.41.
    plan = _finish_plan(
        KeyLevels(resistance=10200.0), 10000.0, 9600.0, 100.0, "structure_generic")
    assert (plan.entry_anchor, plan.plan_stop, plan.target) == (10000.0, 9560.0, 10180.0)
    assert plan.rr == 0.41                       # 좌표·rr 날조 없이 유지(결격은 gap_reason 로만)
    assert plan.gap_reason == "rr_below_floor"


def test_w2s2_rr_exactly_one_not_disqualified():
    """RR 정확히 1.0(경계) = floor 이상 → 결격 아님(gap_reason None). floor 는 strict-below(< 1.0)만 결격."""
    # resistance 10460 → target 10440·RR (440/440)=1.0.
    plan = _finish_plan(
        KeyLevels(resistance=10460.0), 10000.0, 9600.0, 100.0, "structure_generic")
    assert plan.rr == 1.0
    assert plan.gap_reason is None


def test_w2s2_rr_above_floor_not_disqualified():
    """gross RR>1 → 결격 아님(gap_reason None). RR>=1 후보는 종전 거동 byte-identical."""
    plan = _finish_plan(
        KeyLevels(resistance=11000.0), 10000.0, 9600.0, 100.0, "structure_generic")
    assert plan.rr is not None and plan.rr > 1.0
    assert plan.gap_reason is None


def test_w2s2_trail_mode_exempt_from_rr_floor():
    """trail(target None → rr None) = 판정 불성립 = 면제. gap_reason=trail_mode(rr_below_floor 아님)."""
    plan = _finish_plan(
        KeyLevels(resistance=10460.0), 10000.0, 9600.0, 100.0, "b",
        target_policy=TARGET_TRAIL)
    assert plan.target is None and plan.rr is None
    assert plan.gap_reason == "trail_mode"        # 면제 — rr_below_floor 로 오분류 금지


def test_w2s2_no_stop_not_stamped_rr_floor():
    """stop None(ATR 부재) → rr None → rr_below_floor 판정 불성립. gap_reason=no_stop_level 유지."""
    plan = _finish_plan(
        KeyLevels(resistance=10200.0), 10000.0, 9600.0, None, "b")
    assert plan.plan_stop is None and plan.rr is None
    assert plan.gap_reason == "no_stop_level"


def test_w2s2_measured_move_capped_rr_below_floor():
    """mm_capped(impulse) 도 gross RR<1 이면 결격 강등(situation 신규 정책 판정 대상)."""
    plan = _finish_plan(
        KeyLevels(resistance=10200.0, prior_low=9900.0, prior_high=10050.0),
        10000.0, 9600.0, 100.0, "b", target_policy=TARGET_MEASURED_MOVE_CAPPED)
    assert plan.target is not None and plan.rr is not None and plan.rr < 1.0
    assert plan.gap_reason == "rr_below_floor"


def test_w2s2_opposite_band_rr_below_floor():
    """opposite_band(mean_revert) 도 gross RR<1 이면 결격 강등(판정 대상)."""
    plan = _finish_plan(
        KeyLevels(resistance=10200.0), 10000.0, 9600.0, 100.0, "b",
        target_policy=TARGET_OPPOSITE_BAND)
    assert plan.target is not None and plan.rr is not None and plan.rr < 1.0
    assert plan.gap_reason == "rr_below_floor"


def test_w2s2_rr_below_floor_in_schema_whitelist():
    """계약 정합(원칙 A): rr_below_floor 가 SCENARIO_GAP_REASONS 등재분(classify_thesis fail-loud 통과)."""
    from stockbot.shared.contracts.candidate_schema import SCENARIO_GAP_REASONS
    assert "rr_below_floor" in SCENARIO_GAP_REASONS


# ─────────────────────────── S0D S2/S3: generic 구조 시나리오 탈종속 + override 규칙 ──────────────
# 레벨 풍부 후보(멀티TF 전 소스). price 는 지지 존들 위에 두어 generic 지지-눌림이 산출되게.
_KL_RICH = KeyLevels(
    weekly_support=9000.0, ma_support=9200.0, vp_poc=9100.0, vp_val=8900.0,
    supply_zone_lo=9300.0, supply_zone_hi=9350.0,
    support=9400.0, support_zone_lo=9250.0, support_zone_hi=9450.0,
    resistance=10500.0, resistance_zone_lo=10400.0, resistance_zone_hi=10600.0,
    prior_high=10800.0, limit_up_price=13000.0,
)


@pytest.mark.parametrize("playbook", _PLAYBOOKS)
@pytest.mark.parametrize("kl", [_KL_PRESENT, _KL_RICH, _KL_ABSENT],
                         ids=["present", "rich", "absent"])
@pytest.mark.parametrize("atr", [2000.0, 100.0, None], ids=["atr2000", "atr100", "no_atr"])
@pytest.mark.parametrize("price", [None, 10000.0, 0.3], ids=["no_price", "price", "tiny_price"])
def test_s2_resolved_setup_ignores_price_case2_falls_to_shared_generic(playbook, kl, atr, price):
    """override 규칙 S2 + SL4(D3-6) 기계증명. **셋업 진입 앵커가 resolve 된 playbook 후보**는 price 인자
    유무·값과 완전 무관(byte-identical·불변식 1 — watcher/shadow/risk 소비값 불변). 진입 레벨 부재(case②)
    후보는 SL4 로 generic 지지-눌림에 **강등 산출**되며, 이때 값은 archetype-None(playbook=None) 후보의
    generic 과 **동일**해야 한다(공유 generic 경로 재사용·per-playbook 날조 0). ⚠️ case② 강등은 shadow-
    소비 scenario_stop/target 을 바꾼다 → order-path 인접(lead 승인·deep-review 대상)."""
    base = build_trade_plan(playbook, kl, None, atr)                 # price 미지정(구경로)
    with_price = build_trade_plan(playbook, kl, None, atr, price=price)
    got = (with_price.entry_anchor, with_price.plan_stop, with_price.target,
           with_price.rr, with_price.basis)
    if base.entry_anchor is not None:
        # 셋업 진입 앵커 resolve → 좌표 **값**은 price 무관(불변식 1 — 값 변조 금지). 단 price 기반
        # 타당성 veto 2종(ST4 stale_breakout·SH-3.1a entry_unreachable)은 좌표를 "전 None + 사유"로
        # 무효화할 수 있다 — 값을 바꾸는 게 아니라 계획 자체를 기각(watcher 소비값 변조 없음).
        if with_price.gap_reason in ("stale_breakout", "entry_unreachable"):
            assert got == (None, None, None, None, None)
            assert price is not None  # veto 는 price 있어야만 가능(무-price 구경로 byte-identical)
        elif (
            with_price.basis == "pullback_zone"
            and price is not None
            and price > 0
            and atr is not None
            and atr > 0
        ):
            # C4/C5: price+ATR가 검증된 pullback은 최근접 level-map zone과 그 lo를 단일 권위로
            # 쓰므로 구 단일선 plan과 stop이 달라질 수 있다. 진입/스톱의 구조 관계를 검증한다.
            assert with_price.entry_anchor is not None
            assert with_price.plan_stop is not None
            assert with_price.plan_stop < with_price.entry_anchor
        else:
            assert got == (base.entry_anchor, base.plan_stop, base.target, base.rr, base.basis)
    else:
        # case②(진입 레벨 부재) → generic 강등. 공유 generic(archetype-None) 값과 동일(날조 0).
        gen = build_trade_plan(None, kl, None, atr, price=price)
        assert got == (gen.entry_anchor, gen.plan_stop, gen.target, gen.rr, gen.basis)


def test_s3_generic_fill_for_archetype_none_with_price():
    """archetype 없는 후보(playbook None)에 price 주면 generic 지지-눌림 시나리오 실값(손계산 일치).
    entry = price 아래 최근접 지지 존 상단(hi)·stop = 존 하단(lo)-0.4ATR·target = 상위 저항·basis=structure_generic."""
    # price 10000 아래 지지 존: support_zone [9250, 9450](daily_struct 2.0x2) + support 9400.
    # ATR 100·tol 50 → 9400/9450/9250 가 하나의 존으로 병합되진 않음(간격>50). 최근접(hi 최대) 존 = 9450.
    plan = build_trade_plan(None, _KL_RICH, None, 100.0, price=10000.0)
    assert plan.basis == "structure_generic"
    assert plan.entry_anchor is not None and plan.entry_anchor <= 10000.0
    # entry 위 저항(resistance 10500·zone 10400-10600·prior_high 10800)이 있어 target·rr 성립.
    assert plan.target is not None and plan.target > plan.entry_anchor
    assert plan.plan_stop is not None and plan.plan_stop < plan.entry_anchor
    assert plan.rr is not None and plan.rr > 0.0


def test_s3_generic_none_without_price():
    """price 미지정(구 소비자 전부) → archetype 없는 후보는 값 전 None(byte-identical 구거동) +
    gap_reason="no_setup_no_price"(SL4 additive·좌표 값 불변)."""
    assert build_trade_plan(None, _KL_RICH, None, 100.0) == TradePlan(
        None, None, None, None, None, gap_reason="no_setup_no_price"
    )
    assert build_trade_plan("NOT_A_PLAYBOOK", _KL_RICH, None, 100.0) == TradePlan(
        None, None, None, None, None, gap_reason="no_setup_no_price"
    )


def test_s3_generic_honest_none_when_no_support_below_price():
    """degenerate: price 아래 지지 존 전무 → generic None + basis 미표기(honest·날조 0) +
    gap_reason="no_support_zone"(SL4)."""
    # 모든 레벨이 price 위(price 8000, 지지들 9000+) → price 아래 존 0.
    plan = build_trade_plan(None, _KL_RICH, None, 100.0, price=8000.0)
    assert plan == TradePlan(None, None, None, None, None, gap_reason="no_support_zone")
    assert plan.basis is None


def test_s3_generic_none_when_no_levels_at_all():
    """레벨 전무 후보 + price → 지지 존 0 → generic None(honest) + gap_reason="no_support_zone"."""
    assert build_trade_plan(None, KeyLevels(), None, 100.0, price=10000.0) == TradePlan(
        None, None, None, None, None, gap_reason="no_support_zone"
    )


def test_s3_generic_equals_nearest_support_zone_hi():
    """generic 진입 앵커 == nearest_support_zone_below(SSOT) 의 hi(round nearest). 이원화 0 증명."""
    from stockbot.markets.kr.kr_tick import round_to_kr_tick
    from stockbot.structure.level_map import nearest_support_zone_below

    zone = nearest_support_zone_below(_KL_RICH, price=10000.0, daily_atr=100.0)
    assert zone is not None
    _lo, hi = zone
    plan = build_trade_plan(None, _KL_RICH, None, 100.0, price=10000.0)
    assert plan.entry_anchor == float(round_to_kr_tick(hi, "nearest"))


def test_s3_generic_shares_finish_plan_stop_formula():
    """generic 경로 stop = _finish_plan(setup 경로와 동일 산식): floor - 0.4ATR, round-down, min-floor.
    nearest 지지 존(SSOT)을 직접 뽑아 손계산으로 대조(이원화 방지·동일 산식 실증)."""
    from stockbot.structure.level_map import nearest_support_zone_below

    zone = nearest_support_zone_below(_KL_RICH, price=10000.0, daily_atr=100.0)
    assert zone is not None   # nearest 지지 존 = (9400, 9450) — hi 최대 존
    plan = build_trade_plan(None, _KL_RICH, None, 100.0, price=10000.0)
    entry = plan.entry_anchor
    assert entry is not None
    # floor(=존 lo 9400) - 0.4*ATR = 9360. min-floor(entry 9450 - 1.0*100 = 9350) < 9360 이므로
    # raw_stop 9360 > min_floor 9350 → min-floor 로 클램프 = 9350(더 깊은 쪽·과타이트 방지).
    from stockbot.scenario.trade_plan import _K_STOP_MIN_ATR
    assert plan.plan_stop is not None
    assert plan.plan_stop == entry - _K_STOP_MIN_ATR * 100.0  # min-floor 발동 = entry - 1.0*ATR
    assert plan.plan_stop < entry


# ── SL4 (D3-6): 상위 N 시나리오 보장 + gap_reason 6-케이스 분기표 ────────────────────────────────
_GAP_ENTRY_ABSENT = frozenset(
    {
        "no_setup_no_price", "no_support_zone", "no_entry_level",
        "degenerate_entry", "stale_breakout", "entry_unreachable",
    }
)


def test_sl4_gap_reason_branch_table():
    """SL4 D3-6 원칙 H 분기표 전수 — 각 all-None/부분-None 케이스가 정확한 gap_reason 을 스탬프한다.
    좌표는 날조하지 않고 사유만 정직 표기(honest-None)."""
    # 케이스① archetype None ∧ price None → no_setup_no_price
    assert build_trade_plan(None, _KL_RICH, None, 100.0).gap_reason == "no_setup_no_price"
    # 케이스② archetype None ∧ price 有 ∧ 지지존 부재(전 레벨 price 위) → no_support_zone
    assert (
        build_trade_plan(None, _KL_RICH, None, 100.0, price=8000.0).gap_reason == "no_support_zone"
    )
    # 케이스③ archetype None ∧ price 有 ∧ 지지존 有 → generic 산출(entry 有)
    p3 = build_trade_plan(None, _KL_RICH, None, 100.0, price=10000.0)
    assert p3.entry_anchor is not None and p3.basis == "structure_generic"
    # 케이스④ archetype 有 ∧ 진입 레벨 부재 ∧ generic 지지존 부재 → no_entry_level
    #   (INTRADAY_ORB: orb_high 없는 빈 kl · 지지존도 없음)
    assert (
        build_trade_plan("INTRADAY_ORB", KeyLevels(), None, 100.0, price=10000.0).gap_reason
        == "no_entry_level"
    )
    # 케이스④' archetype 有 ∧ 진입 레벨 부재 ∧ generic 지지존 有 → generic 강등 산출(상위 N 보장)
    p4b = build_trade_plan("INTRADAY_ORB", _KL_RICH, None, 100.0, price=10000.0)
    assert p4b.entry_anchor is not None and p4b.basis == "structure_generic"
    # 케이스⑤ archetype 有 ∧ entry≤0(entry_raw<0.5 → nearest round 0.0) → degenerate_entry
    assert (
        build_trade_plan("SWING_BREAKOUT", KeyLevels(resistance=0.3), None, 100.0).gap_reason
        == "degenerate_entry"
    )
    # 케이스⑥ entry·stop 有 ∧ 위 저항 부재(신고가) → target None + trail_mode(honest 트레일 라벨)
    p6 = build_trade_plan("SWING_BREAKOUT", KeyLevels(resistance=80000.0, support=74000.0), None, 2000.0)
    assert p6.entry_anchor is not None and p6.plan_stop is not None
    assert p6.target is None and p6.gap_reason == "trail_mode"
    # 케이스⑦ ST4: 돌파 레벨 이미 한참 아래(price≫entry) → 전 None + stale_breakout
    p7 = build_trade_plan(
        "SWING_BREAKOUT",
        KeyLevels(resistance=80000.0, support=74000.0, prior_high=120000.0),
        None, 2000.0, price=120_000.0,  # (120k-80k)/120k = 33% > 스윙 10%
    )
    assert p7.entry_anchor is None and p7.gap_reason == "stale_breakout"
    # 케이스⑧ SH-3.1a: 아래-대기 진입 앵커가 도달성 지평(ATR x 스윙 5세션) 밖 → 전 None +
    # entry_unreachable (011070 실사고 기하: 현재가 592k·support 앵커 340k·ATR 20k → 갭 252k ≫ 100k)
    p8 = build_trade_plan(
        "SWING_PULLBACK_BUY", KeyLevels(support=340_000.0), None, 20_000.0, price=592_000.0,
    )
    assert p8.entry_anchor is None and p8.gap_reason == "entry_unreachable"
    # 케이스⑧' 대조: 같은 구조인데 지지가 도달권(갭 32k < 100k) → 정상 산출(게이트 미발동)
    p8b = build_trade_plan(
        "SWING_PULLBACK_BUY", KeyLevels(support=560_000.0), None, 20_000.0, price=592_000.0,
    )
    assert p8b.entry_anchor is not None and p8b.gap_reason != "entry_unreachable"
    # 케이스⑧'' generic 경로(archetype None)도 동일 게이트: 최근접 지지 존이 -55% 아래(039030 기하)
    p8c = build_trade_plan(
        None, KeyLevels(support=142_000.0), None, 10_000.0, price=317_000.0,
    )
    assert p8c.entry_anchor is None and p8c.gap_reason == "entry_unreachable"
    # 케이스⑧''' ATR 부재 → ATR 항만 생략·가격 상한(30%)은 여전히 적용: -43% 는 ATR 없이도 차단
    p8d = build_trade_plan(
        "SWING_PULLBACK_BUY", KeyLevels(support=340_000.0), None, None, price=592_000.0,
    )
    assert p8d.gap_reason == "entry_unreachable"
    # 케이스⑧'''' ATR 부재 ∧ 얕은 대기(-5.4% < 30% 상한) → 통과(과차단 없음)
    p8e = build_trade_plan(
        "SWING_PULLBACK_BUY", KeyLevels(support=560_000.0), None, None, price=592_000.0,
    )
    assert p8e.gap_reason != "entry_unreachable"
    # 케이스⑧''''' 급등주 ATR 부풀림(039030 실측: ATR 14%): ATR 지평(1.5x5x44250=332k)이 커도
    # 가격 상한(30% = 95.1k) < 갭 175k → 차단(ATR 폭주가 게이트를 무력화하지 못함)
    p8f = build_trade_plan(
        None, KeyLevels(support=142_000.0), None, 44_250.0, price=317_000.0,
    )
    assert p8f.entry_anchor is None and p8f.gap_reason == "entry_unreachable"


@pytest.mark.parametrize("playbook", (*_PLAYBOOKS, None))
@pytest.mark.parametrize("kl", [_KL_PRESENT, _KL_RICH, _KL_ABSENT],
                         ids=["present", "rich", "absent"])
@pytest.mark.parametrize("atr", [2000.0, 100.0, None], ids=["atr2000", "atr100", "no_atr"])
@pytest.mark.parametrize("price", [None, 10000.0], ids=["no_price", "price"])
def test_sl4_entry_none_implies_gap_reason_invariant(playbook, kl, atr, price):
    """SL4 핵심 불변식(전수): scenario_entry None ⟺ gap_reason ∈ 진입 미산출 4종. entry 산출되면
    gap_reason ∈ {None·no_stop_level·trail_mode·rr_below_floor}(부분-None 사유 + W2-S2 gross RR<1 결격).
    "빈칸 무설명" 이 구조적으로 불가능."""
    plan = build_trade_plan(playbook, kl, None, atr, price=price)
    if plan.entry_anchor is None:
        assert plan.gap_reason in _GAP_ENTRY_ABSENT, (playbook, kl, atr, price, plan.gap_reason)
    else:
        assert plan.gap_reason in (None, "no_stop_level", "trail_mode", "rr_below_floor"), (
            playbook, kl, atr, price, plan.gap_reason
        )


# ─────────────────────────── W2-S1: situation 축 TP 분기 (measured-move·opposite_band) ──────────────
# findings S-3(TP 단일공장)·A-7 해소. situation → target_policy override → _resolve_scenario_target 분기.
# 계약 §5: situationx(위 저항 有/無/신고가)x(recent-leg 유효/퇴화) 분기표 전수 + trail/nearest 파리티.
def test_resolve_target_policy_branch_table():
    """원칙 H 단일표: session 은 템플릿 우선(scan-context) · impulse/mean_revert/trend_continuation 은
    situation 지배 · 그 외 상황·미상은 template.target_policy 유지(byte-identical)."""
    t_nearest = resolve_scenario_template(primary_playbook="SWING_PULLBACK_BUY")   # TARGET_NEAREST
    t_trail = resolve_scenario_template(primary_playbook="SWING_BREAKOUT")          # TARGET_TRAIL
    t_session = resolve_scenario_template(scan_strategy="SCREENER_DAY_SCALP_VOLATILITY")  # SESSION
    # session 우선(situation override 무시) — scalp 청산 정책 보존
    assert resolve_target_policy(t_session, "impulse") == TARGET_SESSION
    assert resolve_target_policy(t_session, "mean_revert") == TARGET_SESSION
    # situation 지배(신규 정책 2종 + 러너 trail)
    assert resolve_target_policy(t_nearest, "impulse") == TARGET_MEASURED_MOVE_CAPPED
    assert resolve_target_policy(t_nearest, "mean_revert") == TARGET_OPPOSITE_BAND
    assert resolve_target_policy(t_nearest, "trend_continuation") == TARGET_TRAIL
    # 그 외 상황 → 템플릿 유지(byte-identical)
    assert resolve_target_policy(t_nearest, "pullback_ladder") == TARGET_NEAREST
    assert resolve_target_policy(t_nearest, "sweep_reclaim") == TARGET_NEAREST
    assert resolve_target_policy(t_trail, "breakout_retest") == TARGET_TRAIL
    assert resolve_target_policy(t_nearest, "gap_fill") == TARGET_NEAREST
    # situation 미상(None) → 템플릿 유지
    assert resolve_target_policy(t_nearest, None) == TARGET_NEAREST


def test_measured_move_capped_branch_table():
    """impulse measured-move: (recent-leg 유효/퇴화) x (위 구조존 有/無[신고가]) 전수."""
    # ① recent-leg 유효 + 위 저항 無(신고가) → recent-legx3 캡 목표(순수 트레일 아님)
    kl_new_high = KeyLevels(prior_low=9000.0, prior_high=10000.0)   # leg=1000·cap=13000·위 존 無
    assert _recent_leg_height(kl_new_high) == 1000.0
    t = _measured_move_capped_target(kl_new_high, 10000.0, 100.0)
    assert t is not None and 12900.0 < t <= 13000.0  # 캡(13000) 근처·open air 목표
    # ② recent-leg 유효 + 위 저항 有(nearest 가 캡보다 가까움) → 보수(nearest) 선택
    kl_near = KeyLevels(prior_low=9000.0, prior_high=10000.0, resistance=11000.0)
    t2 = _measured_move_capped_target(kl_near, 10000.0, 100.0)
    assert t2 == _scenario_target(kl_near, 10000.0, 100.0)  # 가까운 쪽 = nearest 구조존
    assert t2 is not None and t2 < 13000.0
    # ③ recent-leg 퇴화(lo 부재) + 위 저항 有 → nearest-only(honest)
    kl_deg = KeyLevels(prior_high=10000.0, resistance=11000.0)
    assert _recent_leg_height(kl_deg) is None
    assert _measured_move_capped_target(kl_deg, 10000.0, 100.0) == _scenario_target(kl_deg, 10000.0, 100.0)
    # ④ recent-leg 퇴화 + 위 저항 無 → None(트레일 모드 동형·좌표 날조 0)
    assert _measured_move_capped_target(KeyLevels(prior_high=10000.0), 10000.0, 100.0) is None
    # ⑤ recent-leg cap 이 nearest 보다 가까우면 캡이 이긴다(먼 저항으로 RR 부풀림 차단)
    kl_far = KeyLevels(prior_low=9950.0, prior_high=10000.0, resistance=12000.0)  # leg=50·cap=10150
    t5 = _measured_move_capped_target(kl_far, 10000.0, 100.0)
    assert t5 is not None and t5 <= 10150.0  # 캡(10150)이 먼 저항(12000)보다 보수


def test_opposite_band_branch_table():
    """mean_revert opposite band: 저항 계열 존 有/저항 계열 부재 폴백/위 존 전무 전수."""
    # ① 저항 계열 존 有 → 그 존 하단(레인지 상단)
    kl_r = KeyLevels(support=9500.0, resistance=11000.0)
    t = _opposite_band_target(kl_r, 10000.0, 100.0)
    assert t is not None and 10000.0 < t <= 11000.0
    # ② 저항 계열 존 부재(위 존은 prior_high intraday 전고뿐) → nearest 폴백(honest)
    kl_nr = KeyLevels(support=9500.0, prior_high=11000.0)
    assert _opposite_band_target(kl_nr, 10000.0, 100.0) == _scenario_target(kl_nr, 10000.0, 100.0)
    # ③ 위 존 전무(신고가) → None(반대 밴드 부재·honest)
    assert _opposite_band_target(KeyLevels(support=9500.0), 10000.0, 100.0) is None


@pytest.mark.parametrize("policy,func", [
    (TARGET_MEASURED_MOVE_CAPPED, _measured_move_capped_target),
    (TARGET_OPPOSITE_BAND, _opposite_band_target),
])
def test_new_policies_reachable_via_finish_plan(policy, func):
    """_resolve_scenario_target dispatcher 가 신규 정책을 대응 함수로 라우팅(dead 아님)."""
    kl = KeyLevels(prior_low=9000.0, prior_high=10000.0, support=9500.0, resistance=11000.0)
    assert _resolve_scenario_target(kl, 10000.0, 100.0, policy) == func(kl, 10000.0, 100.0)


def test_situation_target_wiring_end_to_end():
    """build_trade_plan 이 situation 을 target_policy 로 배선: S05 impulse=measured · S06 trend=trail ·
    S09 mean_revert=opposite_band. 나머지 전략은 종전(trail/nearest) 유지."""
    # S05 (INTRADAY_MOMENTUM_CHASE·impulse): entry=prior_high·위 저항 無 → measured-move cap 목표(≠None)
    kl5 = KeyLevels(prior_high=10000.0, prior_low=9000.0, support=9500.0)
    p5 = build_trade_plan("INTRADAY_MOMENTUM_CHASE", kl5, None, 100.0)
    assert p5.entry_anchor == 10000.0
    assert p5.target is not None and p5.target > p5.entry_anchor  # 순수 트레일 아님(measured-move)
    # S06 (SWING_TREND_FOLLOW·trend_continuation): 러너 → trail(target None) = 자기충돌 해소
    kl6 = KeyLevels(support=9800.0, support_zone_lo=9600.0, support_zone_hi=10000.0, resistance=10500.0)
    p6 = build_trade_plan("SWING_TREND_FOLLOW", kl6, None, 100.0)
    assert p6.entry_anchor is not None and p6.target is None and p6.gap_reason == "trail_mode"
    # S09 (VALUE_PULLBACK_BUY·mean_revert): opposite band = 저항존 목표(≠None)
    kl9 = KeyLevels(support=9800.0, support_zone_lo=9600.0, support_zone_hi=10000.0, resistance=10500.0)
    p9 = build_trade_plan("VALUE_PULLBACK_BUY", kl9, None, 100.0)
    assert p9.entry_anchor is not None and p9.target is not None and p9.target > p9.entry_anchor


@pytest.mark.parametrize("playbook", [
    "SWING_BREAKOUT", "INTRADAY_ORB", "EVENT_CONTINUATION",  # breakout_retest → trail 유지
    "SWING_PULLBACK_BUY", "INTRADAY_PULLBACK_RETEST", "EVENT_GAP_FILL", "WYCKOFF_SPRING",  # nearest 유지
])
def test_unchanged_strategies_target_policy_byte_identical(playbook):
    """S05/S06/S09 외 전략은 target_policy 가 종전 템플릿과 동일(byte-identical) — situation override 무적용."""
    spec = resolve_strategy(playbook)
    tmpl = resolve_scenario_template(primary_playbook=playbook)
    assert resolve_target_policy(tmpl, spec.situation) == tmpl.target_policy
