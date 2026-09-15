"""S0D Phase0 — 손절 구조화 즉효 수리 회귀 가드 (P0-1~P0-4).

설계 SSOT = flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md §1.
감사 S1: initial stop = tier-ATR(22~44% 과대) → R 임계 미도달. Phase0 수리 =
  P0-1 전 전략 stop_source 배선 · P0-2 buffer SSOT 통일(STOP_BUFFER_ATR) ·
  P0-3 min-floor(STOP_MIN_ATR) · P0-4 손절폭 상한 skip(MAX_STOP_PCT_SWING·shared 판정식).
"""
from __future__ import annotations

import pytest

from stockbot.risk.models import HardBlockCode, PortfolioState, RiskContext
from stockbot.risk.portfolio_gates import stop_width_breached
from stockbot.risk.risk_engine import RiskEngine, RiskParams
from stockbot.scenario.trade_plan import (
    _K_STOP_ATR,
    _K_STOP_MIN_ATR,
    build_trade_plan,
)
from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.shared.quant.risk_sizer import (
    DEFAULT_STOP_BUFFER_ATR,
    DEFAULT_STOP_MIN_ATR,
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
# STR-3(2026-09-15): 단타 4행(S01/S02/S03d/S05)은 그 셋업과 함께 삭제됐다.
_EXPECTED_STOP_SOURCE = {
    "S03s_pullback_swing": "support_zone_lo",
    "S04_swing_breakout": "resistance",
    "S06_trend_follow": "support",
    "S07_gap_fill": "support",
    "S08_event_continuation": "resistance",
    "S09_crr_dip_buy": "support_zone_lo",
    "S10_wyckoff_spring": "support_zone_lo",
}


@pytest.mark.parametrize("strategy_id,expected", sorted(_EXPECTED_STOP_SOURCE.items()))
def test_p0_1_every_strategy_has_stop_source(strategy_id, expected):
    """생존 7전략이 무효화 레벨 stop_source 를 선언(None 폴백 = tier-ATR 22~44% 과대 제거)."""
    spec = next(s for s in STRATEGY_REGISTRY if s.strategy_id == strategy_id)
    assert spec.stop_source == expected


def test_p0_1_no_strategy_left_on_atr_fallback():
    assert all(s.stop_source is not None for s in STRATEGY_REGISTRY)


def _spec_by_id(strategy_id):
    return next(s for s in STRATEGY_REGISTRY if s.strategy_id == strategy_id)


@pytest.mark.parametrize("strategy_id", sorted(_EXPECTED_STOP_SOURCE))
def test_p0_1_stop_source_resolves_from_key_levels(strategy_id):
    """지정 stop_source 필드가 후보 key_levels 에서 값으로 resolve 되는지(7전략 각각·감사 요구 ③)."""
    spec = _spec_by_id(strategy_id)
    kl = KeyLevels(**{spec.stop_source: 50_000.0})
    assert resolve_stop_source_level(spec, kl) == 50_000.0
    # 필드 부재 → None(honest → tier-ATR 폴백)
    assert resolve_stop_source_level(spec, KeyLevels()) is None


# ═══════════════════════════════════ S-U2 진입 TF 스탑 정합(plan_stop_placement)
# STR-3(2026-09-15): "단타(eod_flatten) x daily-scale stop_source → intraday_swing_low 우선"
# override 는 그 게이트(``eod_flatten``)와 함께 삭제됐다 — 남은 셋업은 전부 일봉 지평이라
# stop_source 가 곧 구조 레벨이다. 해당 4 테스트도 그 분기와 함께 삭제.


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

    STR-3(2026-09-15 단타 폐기): 사이저의 min-floor style split(DAY 0.5ATR)과 ``trade_plan`` 의
    DAY 미러 상수는 둘 다 삭제됐다 — 지평이 SWING/ACCUMULATE 뿐이라 하한은 1.0ATR 단일이다."""
    assert _K_STOP_ATR == DEFAULT_STOP_BUFFER_ATR == 0.4
    assert _K_STOP_MIN_ATR == DEFAULT_STOP_MIN_ATR == 1.0
    assert SizingParams().structure_buffer_atr == DEFAULT_STOP_BUFFER_ATR
    assert SizingParams().stop_min_atr == DEFAULT_STOP_MIN_ATR


def test_p0_2_scenario_stop_equals_executed_structure_stop():
    """P0-5 ⑤ 같은 입력이면 시나리오 stop == 실행 structure stop(라운딩만 downstream 차이).

    S03s_pullback_swing(stop_source=support_zone_lo). 시나리오(trade_plan 트레이더 경로)와 실행
    (risk_sizer.size_long structure_stop)이 같은 buffer(STOP_BUFFER_ATR)로 같은 stop 을 낸다 —
    sizer 는 tick 라운딩 안 하고 trade_plan 은 round_down 하므로 sizer stop 을 동일 라운딩하면
    byte-identical."""
    from stockbot.markets.kr.kr_tick import round_to_kr_tick

    spec = resolve_strategy("SWING_PULLBACK_BUY")
    zone_lo, entry, atr = 79_000.0, 81_000.0, 2_000.0
    kl = KeyLevels(support=entry, support_zone_lo=zone_lo, support_zone_hi=entry,
                   support_zone_count=2)

    plan = build_trade_plan("SWING_PULLBACK_BUY", kl, None, atr, spec=spec, prefer_stop_source=True)

    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    sizing = sizer.size_long(
        entry_price=entry, atr=atr, account_equity=10_000_000.0, tier="mega",
        structure_stop=resolve_stop_source_level(spec, kl),
    )
    assert sizing.stop_basis == "structure"
    # 같은 formula: support_zone_lo(79000) - 0.4*2000 = 78200 (min-floor 미발동).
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


# ═════════════════════════════ W2-S5 min-floor — style split 은 STR-3 으로 삭제됨
# 사이저(size_long)·trade_plan 양쪽에서 DAY 0.5ATR 하한이 사라져 하한은 1.0ATR 단일이다
# (``_K_STOP_MIN_ATR`` == ``DEFAULT_STOP_MIN_ATR`` — 위 buffer SSOT 가드가 그 동치를 고정).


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


# STR-3(2026-09-15): DAY(3%) vs SWING(8%) 상한 이원화는 ``RiskParams.max_stop_pct_day`` 와 함께
# 삭제됐다 — 상한은 SWING 단일이라 그 비교 테스트도 사라진다(위 swing cap 테스트가 유일 축).


def test_p0_4_shared_pure_function_branch_table():
    """shared 판정식(portfolio_gates.stop_width_breached) 직접 — order_loop·shadow 공통 소스.

    STR-3(2026-09-15): sleeve 분기(DAY 3% vs SWING 8%)가 삭제돼 상한은 호출부가 넘기는 단일 값이다.
    """
    # 초과: 10% > 8%
    assert stop_width_breached(10_000.0, 9_000.0, cap_frac=0.08)
    # 미초과: 5% < 8%
    assert not stop_width_breached(10_000.0, 9_500.0, cap_frac=0.08)
    # 판정 불가 no-op: entry<=0 · stop None · stop>=entry · stop<=0
    assert not stop_width_breached(0.0, 9_000.0, cap_frac=0.08)
    assert not stop_width_breached(10_000.0, None, cap_frac=0.08)
    assert not stop_width_breached(10_000.0, 10_500.0, cap_frac=0.08)
    assert not stop_width_breached(10_000.0, -5.0, cap_frac=0.08)


def test_p0_4_at_cap_boundary_passes():
    """정확히 상한(=8%)은 통과(초과만 차단)."""
    engine = RiskEngine()
    r = engine.evaluate(_ctx(price=10_000.0, stop=9_200.0, style="SWING"), _portfolio())
    assert r.hard_block != HardBlockCode.STOP_TOO_WIDE


def test_p0_4_applies_to_atr_tier_fallback_too():
    """감사 요구: atr_tier 폴백 경로에도 cap 적용(고변동 micro-cap 이 cap 걸려 skip = 의도된 동작).
    entry 72000 → stop 65000(9.7%) > 8% → REJECT."""
    engine = RiskEngine()
    r = engine.evaluate(_ctx(price=72_000.0, stop=65_000.0, style="SWING", qty=40), _portfolio())
    assert r.hard_block == HardBlockCode.STOP_TOO_WIDE


# ═══════════════════════════════════════════════ P0-4 env 검증 fail-loud
@pytest.mark.parametrize("bad", [-0.01, 0.0, 0.5, 0.9, float("nan"), float("inf")])
def test_p0_4_cap_env_validation_fail_loud(bad):
    """MAX_STOP_PCT_SWING = (0, 0.5) fraction — 음수/0/>=0.5/비유한 = boot fail-loud."""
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
    missing = _ctx(price=10_000.0, stop=None, style="SWING", scenario_backed=True)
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
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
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
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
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
