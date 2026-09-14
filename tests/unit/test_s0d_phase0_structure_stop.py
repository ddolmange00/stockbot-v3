"""S0D Phase0 — 손절 구조화 즉효 수리 회귀 가드 (P0-1~P0-4).

설계 SSOT = flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md §1.
감사 S1: initial stop = tier-ATR(22~44% 과대) → R 임계 미도달. Phase0 수리 =
  P0-1 전 전략 stop_source 배선 · P0-2 buffer SSOT 통일(STOP_BUFFER_ATR) ·
  P0-3 min-floor(STOP_MIN_ATR) · P0-4 손절폭 상한 skip(MAX_STOP_PCT_DAY/SWING·shared 판정식).
"""
from __future__ import annotations

import pytest

from stockbot.risk.models import HardBlockCode, PortfolioState, RiskContext
from stockbot.risk.portfolio_gates import stop_width_breached
from stockbot.risk.risk_engine import RiskEngine, RiskParams
from stockbot.scenario.trade_plan import (
    _K_STOP_ATR,
    _K_STOP_MIN_ATR,
    _K_STOP_MIN_ATR_DAY,
    build_trade_plan,
)
from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.shared.quant.risk_sizer import (
    DEFAULT_STOP_BUFFER_ATR,
    DEFAULT_STOP_MIN_ATR,
    DEFAULT_STOP_MIN_ATR_DAY,
    RiskSizer,
    SizingParams,
)
from stockbot.strategies.strategy_spec import (
    STRATEGY_REGISTRY,
    resolve_stop_source_level,
    resolve_strategy,
)

from ._shadow_keys import _has_pos

# ═══════════════════════════════════════════════════ P0-1 전 전략 stop_source 배선
# 분기표: 각 전략 → 지정 무효화 레벨 필드(breakout=resistance·pullback=support_zone_lo/support).
_EXPECTED_STOP_SOURCE = {
    "S01_orb": "orb_low",
    "S02_vwap_reclaim": "vwap",
    "S03d_pullback_day": "support_zone_lo",
    "S03s_pullback_swing": "support_zone_lo",
    "S04_swing_breakout": "resistance",
    "S05_momentum_chase": "prior_high",
    "S06_trend_follow": "support",
    "S07_gap_fill": "support",
    "S08_event_continuation": "resistance",
}


@pytest.mark.parametrize("strategy_id,expected", sorted(_EXPECTED_STOP_SOURCE.items()))
def test_p0_1_every_strategy_has_stop_source(strategy_id, expected):
    """전 9전략이 무효화 레벨 stop_source 를 선언(None 폴백 = tier-ATR 22~44% 과대 제거)."""
    spec = next(s for s in STRATEGY_REGISTRY if s.strategy_id == strategy_id)
    assert spec.stop_source == expected


def test_p0_1_no_strategy_left_on_atr_fallback():
    assert all(s.stop_source is not None for s in STRATEGY_REGISTRY)


def _spec_by_id(strategy_id):
    return next(s for s in STRATEGY_REGISTRY if s.strategy_id == strategy_id)


@pytest.mark.parametrize("strategy_id", sorted(_EXPECTED_STOP_SOURCE))
def test_p0_1_stop_source_resolves_from_key_levels(strategy_id):
    """지정 stop_source 필드가 후보 key_levels 에서 값으로 resolve 되는지(9전략 각각·감사 요구 ③)."""
    spec = _spec_by_id(strategy_id)
    kl = KeyLevels(**{spec.stop_source: 50_000.0})
    assert resolve_stop_source_level(spec, kl) == 50_000.0
    # 필드 부재 → None(honest → tier-ATR 폴백)
    assert resolve_stop_source_level(spec, KeyLevels()) is None


# ═══════════════════════════════════ S-U2 진입 TF 스탑 정합(plan_stop_placement)
# 단타 전략 x daily-scale stop_source 일 때만 intraday_swing_low 우선. 스탑 TF ≠ 진입 TF(-44%) 해소.

@pytest.mark.parametrize("strategy_id", ["S03d_pullback_day", "S05_momentum_chase"])
def test_su2_intraday_pref_for_daily_scale_intraday_strategy(strategy_id):
    """단타(eod_flatten) x daily-scale stop_source → intraday_swing_low(근접·타이트) 우선."""
    spec = _spec_by_id(strategy_id)
    assert spec.eod_flatten is True
    # 먼 daily 레벨(40000) + 가까운 진입TF 구조(48000) 동시 존재 → 48000 선택.
    kl = KeyLevels(**{spec.stop_source: 40_000.0}, intraday_swing_low=48_000.0)
    assert resolve_stop_source_level(spec, kl) == 48_000.0


@pytest.mark.parametrize("strategy_id", ["S01_orb", "S02_vwap_reclaim"])
def test_su2_no_pref_for_intraday_native_source(strategy_id):
    """orb_low·vwap = 이미 진입 TF-native → 덮지 않는다(각 전략 고유 논지 보존·§3-K)."""
    spec = _spec_by_id(strategy_id)
    assert spec.eod_flatten is True
    kl = KeyLevels(**{spec.stop_source: 40_000.0}, intraday_swing_low=48_000.0)
    assert resolve_stop_source_level(spec, kl) == 40_000.0   # native source 유지


@pytest.mark.parametrize("strategy_id", ["S03s_pullback_swing", "S06_trend_follow",
                                         "S04_swing_breakout", "S08_event_continuation"])
def test_su2_no_pref_for_swing_strategy(strategy_id):
    """스윙/이벤트(eod_flatten=False) = 진입 TF 가 일봉 → daily 스탑 유지(무변경)."""
    spec = _spec_by_id(strategy_id)
    assert spec.eod_flatten is False
    kl = KeyLevels(**{spec.stop_source: 40_000.0}, intraday_swing_low=48_000.0)
    assert resolve_stop_source_level(spec, kl) == 40_000.0


def test_su2_fallback_when_intraday_absent_or_invalid():
    """intraday_swing_low 부재/비유한 → 기존 daily stop_source 폴백(byte-identical)."""
    spec = _spec_by_id("S03d_pullback_day")
    assert resolve_stop_source_level(spec, KeyLevels(support_zone_lo=40_000.0)) == 40_000.0
    nan_kl = KeyLevels(support_zone_lo=40_000.0, intraday_swing_low=float("nan"))
    assert resolve_stop_source_level(spec, nan_kl) == 40_000.0


def test_su2_executed_stop_is_tight_intraday_not_wide_daily():
    """end-to-end: 단타 후보의 실행 structure stop 이 먼 일봉(-20%)이 아니라 진입TF(-3%)로 배치.

    owner 지적 -44% 스탑(스탑 TF ≠ 진입 TF)의 실 해소 증명 — S03d(support_zone_lo 8000=-20%) 대신
    intraday_swing_low(9700=-3%) 로 사이징되어 스탑이 타이트해진다(1R 예산 고정·qty 는 커짐)."""
    spec = _spec_by_id("S03d_pullback_day")
    kl = KeyLevels(support_zone_lo=8_000.0, intraday_swing_low=9_700.0)
    structure_stop = resolve_stop_source_level(spec, kl)
    assert structure_stop == 9_700.0   # 일봉 8000 이 아니라 진입TF 9700
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    s = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                        tier="mega", structure_stop=structure_stop)
    assert s.stop_basis == "structure"
    # 9700 - 0.4*300 = 9580 (dist 420 > min-floor 300 → floor 미발동). 스탑폭 4.2% ≪ 일봉 -20%.
    assert s.stop_loss == 9_580.0


def test_p0_4_breakout_stop_below_entry():
    """P0-5 ④ breakout stop < entry (= resistance - buffer). S04 트레이더 경로."""
    spec = resolve_strategy("SWING_BREAKOUT")
    assert spec.stop_source == "resistance"
    kl = KeyLevels(resistance=80_000.0, prior_high=88_000.0)
    plan = build_trade_plan("SWING_BREAKOUT", kl, None, 2_000.0, spec=spec, prefer_stop_source=True)
    assert plan.entry_anchor == 80_000.0
    assert plan.plan_stop is not None and plan.plan_stop < plan.entry_anchor
    # breakout 은 entry==resistance(stop_source) → floor==entry → min-floor(1.0*ATR) 적용
    # (safety-audit S2·2026-07-15: 실행기 risk_sizer 가 항상 >=1.0ATR 이므로 build_trade_plan 도 정합).
    # stop = entry - 1.0*ATR(2000) = 78000 (구 0.4ATR[79200] = 스캐너-실행 파리티 파괴 → 수정).
    assert plan.plan_stop == 78_000.0


# ═══════════════════════════════════════════════ P0-2 buffer SSOT 통일 + byte-identity
def test_p0_2_buffer_ssot_drift_guard():
    """trade_plan._K_STOP_ATR == risk_sizer.DEFAULT_STOP_BUFFER_ATR (프로세스/의존 경계로 리터럴
    복제하되 여기서 두 곳 동일을 기계 강제 — 하나만 바뀌면 실패).

    W2-S5(2026-07-17): min-floor 를 style split(DAY 0.5 / SWING 1.0)로 파라미터화 — 드리프트 가드도
    style-aware. trade_plan(_K_STOP_MIN_ATR{,_DAY})와 risk_sizer(DEFAULT_STOP_MIN_ATR{,_DAY})가 두
    style 하한을 동일 선언해야 스캐너 표시 stop == 실행 structure stop 파리티가 유지된다."""
    assert _K_STOP_ATR == DEFAULT_STOP_BUFFER_ATR == 0.4
    # SWING 하한 = 1.0 불변(byte-identical parity)
    assert _K_STOP_MIN_ATR == DEFAULT_STOP_MIN_ATR == 1.0
    # DAY 하한 = 0.5(W2-S5 style split — 타이트 구조 단타 whipsaw 방어 유지하되 하한 완화)
    assert _K_STOP_MIN_ATR_DAY == DEFAULT_STOP_MIN_ATR_DAY == 0.5
    assert SizingParams().structure_buffer_atr == DEFAULT_STOP_BUFFER_ATR
    assert SizingParams().stop_min_atr == DEFAULT_STOP_MIN_ATR
    assert SizingParams().stop_min_atr_day == DEFAULT_STOP_MIN_ATR_DAY


def test_p0_2_scenario_stop_equals_executed_structure_stop():
    """P0-5 ⑤ 같은 입력이면 시나리오 stop == 실행 structure stop(라운딩만 downstream 차이).

    S01_orb(stop_source=orb_low). 시나리오(trade_plan 트레이더 경로)와 실행(risk_sizer.size_long
    structure_stop)이 같은 buffer(STOP_BUFFER_ATR)로 같은 stop 을 낸다 — sizer 는 tick 라운딩 안 하고
    trade_plan 은 round_down 하므로 sizer stop 을 동일 라운딩하면 byte-identical."""
    from stockbot.markets.kr.kr_tick import round_to_kr_tick

    spec = resolve_strategy("INTRADAY_ORB")
    orb_low, entry, atr = 79_000.0, 81_000.0, 2_000.0
    kl = KeyLevels(orb_high=entry, orb_low=orb_low, support=70_000.0)

    plan = build_trade_plan("INTRADAY_ORB", kl, None, atr, spec=spec, prefer_stop_source=True)

    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    sizing = sizer.size_long(
        entry_price=entry, atr=atr, account_equity=10_000_000.0, tier="mega",
        structure_stop=resolve_stop_source_level(spec, kl),
    )
    assert sizing.stop_basis == "structure"
    # 같은 formula: orb_low(79000) - 0.4*2000 = 78200 (min-floor 미발동).
    assert sizing.stop_loss == 78_200.0
    assert plan.plan_stop == float(round_to_kr_tick(sizing.stop_loss, "down"))
    assert plan.plan_stop == 78_200.0  # 이미 tick-정렬 → 동일 값


# ═══════════════════════════════════════════════════════════ P0-3 min-floor
def test_p0_3_min_floor_widens_too_tight_structure_stop():
    """구조 스톱이 진입가 초근접 → (entry-stop) < STOP_MIN_ATR*ATR → stop = entry - 1.0*ATR."""
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    # entry=10000·atr=300·structure_stop=9990 → buffer stop 9870(dist 130 < 300) → floor 9700.
    s = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                        tier="mega", structure_stop=9_990.0)
    assert s.stop_loss == 9_700.0
    assert s.stop_basis == "structure+floor"
    assert (10_000.0 - s.stop_loss) == DEFAULT_STOP_MIN_ATR * 300.0


def test_p0_3_min_floor_not_applied_when_structure_deep_enough():
    """구조 스톱이 이미 min-floor 보다 깊으면 floor 미발동(structure basis 유지)."""
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    # structure_stop=9000 → buffer 8880(dist 1120 >> 300) → floor(entry-300=9700) 위 → 미발동.
    s = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                        tier="mega", structure_stop=9_000.0)
    assert s.stop_loss == 8_880.0
    assert s.stop_basis == "structure"


def test_p0_3_min_floor_only_structure_path_not_tier():
    """tier-ATR 경로(structure_stop 미지정)는 floor 미적용(배수 1.0~2.5 라 불요)."""
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    s = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0, tier="mega")
    assert s.stop_basis == "atr_tier"  # 1.0*300 = 9700, floor 로직 미개입


# ═══════════════════════════════════════════════ W2-S5 min-floor style split (A-5)
def test_w2s5_day_min_floor_tighter_than_swing():
    """단타(eod_flatten=True)는 min-floor 0.5ATR·스윙은 1.0ATR. 구조 스톱 초근접 → 양 style 모두
    floor 발동하되 DAY 하한이 더 얕아(=타이트 스탑·더 높음) qty 는 커진다(1R 예산 고정·스톱 타이트닝)."""
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    # structure_stop=9990 → buffer stop 9870(dist 130 < 두 floor 모두) → 양쪽 floor 발동.
    day = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                          tier="mega", structure_stop=9_990.0, eod_flatten=True)
    swing = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                            tier="mega", structure_stop=9_990.0, eod_flatten=False)
    assert day.stop_basis == swing.stop_basis == "structure+floor"
    # DAY = entry - 0.5*ATR = 9850 · SWING = entry - 1.0*ATR = 9700
    assert (10_000.0 - day.stop_loss) == DEFAULT_STOP_MIN_ATR_DAY * 300.0 == 150.0
    assert (10_000.0 - swing.stop_loss) == DEFAULT_STOP_MIN_ATR * 300.0 == 300.0
    assert day.stop_loss > swing.stop_loss           # DAY 스탑 타이트(더 높음)
    assert day.qty > swing.qty                       # 타이트 스탑 → per_share_risk 작음 → qty 큼


def test_w2s5_size_long_default_is_swing_byte_identical():
    """eod_flatten 미지정(기본 False) = SWING 1.0 floor = 종전 거동 byte-identical(무접촉 호출부 안전)."""
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    explicit_swing = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                                     tier="mega", structure_stop=9_990.0, eod_flatten=False)
    default = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                              tier="mega", structure_stop=9_990.0)
    assert default.stop_loss == explicit_swing.stop_loss == 9_700.0


def test_w2s5_stop_min_atr_day_validation_fail_loud():
    """STOP_MIN_ATR_DAY > 0 — 0/음수/비유한 = boot fail-loud(stop_min_atr 동형 가드)."""
    for bad in (-0.1, 0.0, float("nan"), float("inf")):
        with pytest.raises(ValueError, match="stop_min_atr_day"):
            SizingParams(stop_min_atr_day=bad)


def test_w2s5_trade_plan_day_scenario_stop_uses_half_atr_floor():
    """W2-S5: build_trade_plan(단타)의 시나리오 표시 stop 도 0.5ATR floor — 실행 size_long(eod_flatten)
    파리티(§3-J 이원화 방지). SWING 셋업은 1.0 불변(byte-identical)."""
    atr = 300.0
    # INTRADAY_ORB(S01_orb·eod_flatten=True): entry=orb_high, floor=orb_low 초근접 → 0.5ATR floor 발동.
    kl_day = KeyLevels(orb_high=10_000.0, orb_low=9_990.0, support=9_000.0)
    day_plan = build_trade_plan("INTRADAY_ORB", kl_day, None, atr)
    assert day_plan.plan_stop == 10_000.0 - _K_STOP_MIN_ATR_DAY * atr == 9_850.0
    # SWING_BREAKOUT(eod_flatten=False): entry==resistance==stop_source → floor==entry → 1.0ATR floor.
    kl_swing = KeyLevels(resistance=10_000.0, prior_high=11_000.0)
    swing_plan = build_trade_plan("SWING_BREAKOUT", kl_swing, None, atr)
    assert swing_plan.plan_stop == 10_000.0 - _K_STOP_MIN_ATR * atr == 9_700.0


# ═══════════════════════════════════════════════════ P0-4 손절폭 상한 skip 게이트
def _ctx(*, price=10_000.0, stop, style=None, qty=10, scenario_backed=False):
    return RiskContext(
        symbol="005930", proposed_price=price, proposed_stop_loss=stop, proposed_qty=qty,
        current_spread_pct=0.1, volume_ratio=1.5, candidate_risk_flags=(),
        rsi_14=None, is_mtf_aligned=True, sector_score=70.0, style=style,
        scenario_backed=scenario_backed,
    )


def _portfolio():
    return PortfolioState(
        kill_switch_active=False, daily_pnl_pct=0.0, open_symbols=frozenset(),
        account_equity=10_000_000.0, data_quality_status="OK",
    )


def test_p0_4_swing_cap_rejects_wide_stop():
    """P0-5 ① SWING(8%): entry 10000·stop 9000(10%) → reject / stop 9400(6%) → pass."""
    engine = RiskEngine()
    wide = engine.evaluate(_ctx(price=10_000.0, stop=9_000.0, style="SWING"), _portfolio())
    assert wide.hard_block == HardBlockCode.STOP_TOO_WIDE
    ok = engine.evaluate(_ctx(price=10_000.0, stop=9_400.0, style="SWING"), _portfolio())
    assert ok.hard_block != HardBlockCode.STOP_TOO_WIDE


def test_p0_4_day_cap_tighter_than_swing():
    """DAY(3%) 상한이 SWING(8%) 보다 타이트 — 같은 5% stop 이 DAY 는 reject·SWING 은 pass."""
    engine = RiskEngine()
    day = engine.evaluate(_ctx(price=10_000.0, stop=9_500.0, style="DAY"), _portfolio())  # 5%
    assert day.hard_block == HardBlockCode.STOP_TOO_WIDE
    swing = engine.evaluate(_ctx(price=10_000.0, stop=9_500.0, style="SWING"), _portfolio())
    assert swing.hard_block != HardBlockCode.STOP_TOO_WIDE


def test_p0_4_none_style_uses_day_cap_conservative():
    """style None/기타 → DAY 상한(더 타이트·unknown 이 느슨한 상한 미승계)."""
    engine = RiskEngine()
    r = engine.evaluate(_ctx(price=10_000.0, stop=9_500.0, style=None), _portfolio())  # 5% > DAY 3%
    assert r.hard_block == HardBlockCode.STOP_TOO_WIDE


def test_p0_4_shared_pure_function_branch_table():
    """shared 판정식(portfolio_gates.stop_width_breached) 직접 — order_loop·shadow 공통 소스."""
    # 초과(DAY): 5% > 3%
    assert stop_width_breached(10_000.0, 9_500.0, style="DAY", day_cap_frac=0.03, swing_cap_frac=0.08)
    # 미초과(SWING): 5% < 8%
    assert not stop_width_breached(10_000.0, 9_500.0, style="SWING", day_cap_frac=0.03, swing_cap_frac=0.08)
    # 판정 불가 no-op: entry<=0 · stop None · stop>=entry · stop<=0
    assert not stop_width_breached(0.0, 9_000.0, style="DAY", day_cap_frac=0.03, swing_cap_frac=0.08)
    assert not stop_width_breached(10_000.0, None, style="DAY", day_cap_frac=0.03, swing_cap_frac=0.08)
    assert not stop_width_breached(10_000.0, 10_500.0, style="DAY", day_cap_frac=0.03, swing_cap_frac=0.08)
    assert not stop_width_breached(10_000.0, -5.0, style="DAY", day_cap_frac=0.03, swing_cap_frac=0.08)


def test_p0_4_at_cap_boundary_passes():
    """정확히 상한(=3%)은 통과(> 판정 — >가 아니라 초과만 차단)."""
    engine = RiskEngine()
    r = engine.evaluate(_ctx(price=10_000.0, stop=9_700.0, style="DAY"), _portfolio())  # 정확히 3%
    assert r.hard_block != HardBlockCode.STOP_TOO_WIDE


def test_p0_4_applies_to_atr_tier_fallback_too():
    """감사 요구: atr_tier 폴백 경로에도 cap 적용(고변동 micro-cap 이 cap 걸려 skip = 의도된 동작).
    micro tier(2.5xATR) atr=1000·entry 72000 → stop 69500(3.47%) > DAY 3% → REJECT."""
    engine = RiskEngine()
    r = engine.evaluate(_ctx(price=72_000.0, stop=69_500.0, style="DAY", qty=40), _portfolio())
    assert r.hard_block == HardBlockCode.STOP_TOO_WIDE


# ═══════════════════════════════════════════════ P0-4 env 검증 fail-loud
@pytest.mark.parametrize("bad", [-0.01, 0.0, 0.5, 0.9, float("nan"), float("inf")])
def test_p0_4_cap_env_validation_fail_loud(bad):
    """MAX_STOP_PCT_DAY/SWING = (0, 0.5) fraction — 음수/0/>=0.5/비유한 = boot fail-loud."""
    with pytest.raises(ValueError, match="max_stop_pct_day"):
        RiskParams(max_stop_pct_day=bad)
    with pytest.raises(ValueError, match="max_stop_pct_swing"):
        RiskParams(max_stop_pct_swing=bad)


@pytest.mark.parametrize("bad", [-0.1, 0.0, float("nan"), float("inf")])
def test_p0_3_stop_min_atr_validation_fail_loud(bad):
    """STOP_MIN_ATR > 0 — 0/음수/비유한 = boot fail-loud."""
    with pytest.raises(ValueError, match="stop_min_atr"):
        SizingParams(stop_min_atr=bad)


# ═══════════════════════════════════ EB-0: 시나리오 백드 stop-width hard 제거
def test_eb0_scenario_backed_wide_stop_allowed():
    """EB-0: scenario_backed=True 이면 넓은 stop 도 STOP_TOO_WIDE hard 아님(qty>0 전제).
    1R/heat/naked 는 별 게이트. 비시나리오(default)는 P0-4 유지."""
    engine = RiskEngine()
    wide = _ctx(price=10_000.0, stop=9_000.0, style="SWING")  # 10% > SWING 8%
    assert engine.evaluate(wide, _portfolio()).hard_block == HardBlockCode.STOP_TOO_WIDE
    backed = _ctx(price=10_000.0, stop=9_000.0, style="SWING", scenario_backed=True, qty=5)
    r = engine.evaluate(backed, _portfolio())
    assert r.hard_block != HardBlockCode.STOP_TOO_WIDE
    assert r.allowed is True


def test_eb0_scenario_backed_still_blocks_missing_stop_and_heat():
    """EB-0 면제 범위 = stop-width only. missing stop · heat 불변."""
    engine = RiskEngine()
    missing = _ctx(price=10_000.0, stop=None, style="DAY", scenario_backed=True)
    assert engine.evaluate(missing, _portfolio()).hard_block == HardBlockCode.MISSING_STOP_LOSS
    # heat: open_risk 이미 cap, 추가 제안 risk 가 한도 이상 → PORTFOLIO_HEAT
    # entry 10000 stop 9000 qty 100 → proposal risk = 1000*100 = 100_000
    # equity 10M · heat 6% = 600_000; open_risk 550_000 + 100_000 = 650_000 ≥ 600k → block
    heat_ctx = _ctx(price=10_000.0, stop=9_000.0, style="SWING", scenario_backed=True, qty=100)
    heat_pf = PortfolioState(
        kill_switch_active=False, daily_pnl_pct=0.0, open_symbols=frozenset(),
        account_equity=10_000_000.0, data_quality_status="OK", open_risk_krw=550_000.0,
    )
    assert engine.evaluate(heat_ctx, heat_pf).hard_block == HardBlockCode.PORTFOLIO_HEAT


def test_eb0_qty_zero_invalid_proposal_even_when_scenario_backed():
    """넓은 stop 으로 sizer 가 qty=0 이면 진입 경로가 proposal 단계에서 막힘(hard ≠ STOP_TOO_WIDE)."""
    engine = RiskEngine()
    r = engine.evaluate(
        _ctx(price=10_000.0, stop=7_000.0, style="SWING", scenario_backed=True, qty=0),
        _portfolio(),
    )
    assert r.allowed is False
    assert r.hard_block == HardBlockCode.INVALID_PROPOSAL
    assert r.hard_block != HardBlockCode.STOP_TOO_WIDE


# ═══════════════════════════════════ P0-4 shadow 미러 → EB-0 시나리오 백드 허용
def test_eb0_shadow_wide_stop_enters_when_qty_positive(tmp_path):
    """EB-0: shadow 시나리오 백드 — DAY 기본 상한(3%) 초과 stop 이어도 qty>0 이면 진입.
    (구 P0-4 shadow mirror 는 hard REJECT 였음 → demote.)"""
    from datetime import UTC, datetime

    from stockbot.app.runtime.shadow_lifecycle import ShadowBook
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
    )
    from stockbot.shared.contracts.feed_models import PriceSnapshot
    from stockbot.shared.utils.time_utils import market_trading_date

    now = datetime(2026, 6, 29, 1, 0, 0, tzinfo=UTC)
    cand = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72_000.0, support=70_000.0, resistance=80_000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,  # micro → 2.5xATR
        scenario_entry=72_000.0, scenario_stop=70_000.0, scenario_target=80_000.0,
    )
    snap = PriceSnapshot(symbol="005930", ts_iso="2026-06-29T01:00:00+00:00", price=72_000.0)

    # 기본 DAY 상한(3%) — micro 2.5xATR(~3.47%) 이어도 EB-0 이후 진입(1R qty).
    book = ShadowBook(
        tmp_path / "eb0",
        run_id="counterfactual-eb0",
        sizing_params=SizingParams(),
        session_date=market_trading_date("KR", now),
    )
    assert book.consider_entry(cand, snap, would_trigger=True, now=now, atr=1000.0) is True
    assert _has_pos(book, "005930")


def test_eb0_shadow_qty_zero_skips(tmp_path):
    """EB-0: 1R 예산으로 1주도 못 사면 stop-width 가 아니라 사이징 skip (포지션 0)."""
    from datetime import UTC, datetime

    from stockbot.app.runtime.shadow_lifecycle import ShadowBook
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
    )
    from stockbot.shared.contracts.feed_models import PriceSnapshot
    from stockbot.shared.utils.time_utils import market_trading_date

    now = datetime(2026, 6, 29, 1, 0, 0, tzinfo=UTC)
    # 매우 넓은 구조 stop + 극소 risk budget → raw_qty < 1
    cand = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72_000.0, support=10_000.0, resistance=80_000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72_000.0, scenario_stop=10_000.0, scenario_target=80_000.0,
    )
    snap = PriceSnapshot(symbol="005930", ts_iso="2026-06-29T01:00:00+00:00", price=72_000.0)
    book = ShadowBook(
        tmp_path / "eb0_zero",
        run_id="counterfactual-eb0-zero",
        risk_budget_krw=100.0,  # 1주도 못 사는 예산
        sizing_params=SizingParams(),
        session_date=market_trading_date("KR", now),
    )
    assert book.consider_entry(cand, snap, would_trigger=True, now=now, atr=1000.0) is False
    assert not _has_pos(book, "005930")
