"""flow/13 S00 P2-1 — graded conviction 결정론 5축 점수 분기표 (원칙 H).

축: confluence / rvol / trend / extension / sector. 부재=0점(honest-absent)·등급 경계
(A>=3 / B 1~2 / C<=0)·배수 단조(A>=B>=C)·전략별 오버라이드·params 검증.
"""
from __future__ import annotations

import pytest

from stockbot.entry.conviction import ConvictionParams, grade_entry
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

from ._shadow_keys import _pos


def _cand(
    *,
    playbook: str = "INTRADAY_ORB",
    support_zone_count: int | None = None,
    engine_votes: tuple = (),
) -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(
            orb_high=72000.0, support=70000.0, resistance=80000.0,
            support_zone_lo=69500.0 if support_zone_count else None,
            support_zone_hi=70000.0 if support_zone_count else None,
            support_zone_count=support_zone_count,
        ),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=engine_votes,
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _grade(cand=None, **kw):
    defaults = {
        "entry_price": 72000.0,
        "trigger_level": None,
        "rvol_band": None,
    }
    defaults.update(kw)
    return grade_entry(cand or _cand(), **defaults)


# ----------------------------------------------------------------- 부재 = 0점 (honest-absent)
def test_all_signals_absent_scores_zero_grade_c():
    g = _grade()
    assert g.score == 0 and g.grade == "C" and g.risk_multiplier == 0.5
    assert g.inputs == {"confluence": 0, "rvol": 0, "trend": 0, "extension": 0, "sector": 0}


# ----------------------------------------------------------------- 축별 분기
def test_confluence_axis():
    assert _grade(_cand(support_zone_count=2)).inputs["confluence"] == 1
    assert _grade(_cand(support_zone_count=1)).inputs["confluence"] == 0
    assert _grade(_cand(support_zone_count=None)).inputs["confluence"] == 0


def test_rvol_axis():
    assert _grade(rvol_band="rvol_confirmed").inputs["rvol"] == 1
    assert _grade(rvol_band="rvol_soft_zone").inputs["rvol"] == 0
    assert _grade(rvol_band=None).inputs["rvol"] == 0


def test_trend_axis():
    assert _grade(_cand(engine_votes=("STOCK_TREND_UPTREND",))).inputs["trend"] == 1
    assert _grade(_cand(engine_votes=("STOCK_TREND_DOWNTREND",))).inputs["trend"] == -1
    assert _grade(_cand(engine_votes=("STOCK_TREND_SIDEWAYS",))).inputs["trend"] == 0
    assert _grade(_cand(engine_votes=())).inputs["trend"] == 0


def test_sector_axis():
    # I3 강섹터x승자: SECTOR_LEADING=+1·SECTOR_LAGGING=-1·미분류=0.
    assert _grade(_cand(engine_votes=("SECTOR_LEADING",))).inputs["sector"] == 1
    assert _grade(_cand(engine_votes=("SECTOR_LAGGING",))).inputs["sector"] == -1
    assert _grade(_cand(engine_votes=())).inputs["sector"] == 0


def test_sector_axis_lifts_grade():
    # 강섹터x승자 = confluence+trend+sector 3축 → score 3 → A(강섹터가 등급 상승 = 사이징 확대).
    g = _grade(_cand(support_zone_count=2,
                     engine_votes=("STOCK_TREND_UPTREND", "SECTOR_LEADING")))
    assert g.inputs["sector"] == 1 and g.inputs["trend"] == 1
    assert g.score == 3 and g.grade == "A"
    # 후행섹터는 등급 강등(약섹터 사이징 축소)
    weak = _grade(_cand(support_zone_count=2, engine_votes=("SECTOR_LAGGING",)))
    assert weak.inputs["sector"] == -1 and weak.score == 0


def test_extension_axis():
    # 트리거 72000: 진입 72500 = +0.69% <= 1% → +1 · 74500 = +3.47% > 2.5% → -1 · 중간 = 0
    assert _grade(entry_price=72500.0, trigger_level=72000.0).inputs["extension"] == 1
    assert _grade(entry_price=74500.0, trigger_level=72000.0).inputs["extension"] == -1
    assert _grade(entry_price=73200.0, trigger_level=72000.0).inputs["extension"] == 0
    assert _grade(entry_price=72500.0, trigger_level=None).inputs["extension"] == 0
    assert _grade(entry_price=72500.0, trigger_level=0.0).inputs["extension"] == 0


def test_context_multipliers_regime_and_vol():
    # P3: 레짐은 grade 축이 아니라 컨텍스트 연속 배수 한 곳(이중계상 금지). BREAKOUT: bear 0.6 /
    # sideways 0.8 / bull 1.0. R4(2026-07-19): PULLBACK/RECLAIM 도 완만 감쇠(bear 0.8·sideways 0.9
    # — 구 1.0 폐기·감쇠만 = 순수 위험 감소). playbook 미상 = 1.0 유지.
    from stockbot.entry.conviction import ContextMultParams, context_multipliers

    b = _grade(rvol_band="rvol_confirmed")  # B급(1.0x)
    ctx = context_multipliers(
        b, playbook="INTRADAY_ORB", kospi_regime_state="bear",
        realized_vol_annual_pct=None,
    )
    assert ctx.regime_mult == 0.6 and ctx.vol_mult == 1.0
    assert ctx.final_multiplier == 0.6
    assert context_multipliers(
        b, playbook="INTRADAY_ORB", kospi_regime_state="sideways", realized_vol_annual_pct=None,
    ).regime_mult == 0.8
    # R4: 비-BREAKOUT 완만 감쇠(bear 0.8·sideways 0.9)·미상 playbook = 1.0(정직 중립).
    assert context_multipliers(
        b, playbook="SWING_PULLBACK_BUY", kospi_regime_state="bear", realized_vol_annual_pct=None,
    ).regime_mult == 0.8
    assert context_multipliers(
        b, playbook="SWING_PULLBACK_BUY", kospi_regime_state="sideways", realized_vol_annual_pct=None,
    ).regime_mult == 0.9
    assert context_multipliers(
        b, playbook=None, kospi_regime_state="bear", realized_vol_annual_pct=None,
    ).regime_mult == 1.0
    # vol-targeting: target 12% / realized 24% = 0.5(하한 클램프) · 6% = 2.0→상한 1.5
    assert context_multipliers(
        b, playbook=None, kospi_regime_state=None, realized_vol_annual_pct=24.0,
    ).vol_mult == 0.5
    assert context_multipliers(
        b, playbook=None, kospi_regime_state=None, realized_vol_annual_pct=6.0,
    ).vol_mult == 1.5
    # 체인 클램프: A급 1.5 x vol 1.5 x regime 1.0 = 2.25 → 2.0 캡
    a = _grade(_cand(support_zone_count=2, engine_votes=("STOCK_TREND_UPTREND",)),
               rvol_band="rvol_confirmed")
    assert a.grade == "A"
    capped = context_multipliers(
        a, playbook="SWING_PULLBACK_BUY", kospi_regime_state=None, realized_vol_annual_pct=6.0,
    )
    assert capped.final_multiplier == 2.0
    # params 검증: 레짐 감쇠 하한 0.5(소프트 전용 — 하드 게이트化 금지)
    import pytest as _pt
    with _pt.raises(ValueError):
        ContextMultParams(regime_mult_bear_breakout=0.3)


# ----------------------------------------------------------------- 등급 경계·배수
def test_grade_boundaries_and_multipliers():
    # 4축 만점: confluence+rvol+trend+extension = 4 → A
    full = grade_entry(
        _cand(support_zone_count=3, engine_votes=("STOCK_TREND_UPTREND",)),
        entry_price=72100.0, trigger_level=72000.0, rvol_band="rvol_confirmed",
    )
    assert full.score == 4 and full.grade == "A" and full.risk_multiplier == 1.5
    # 정확히 3점 = A 경계
    three = grade_entry(
        _cand(support_zone_count=2, engine_votes=("STOCK_TREND_UPTREND",)),
        entry_price=72100.0, trigger_level=72000.0, rvol_band=None,
    )
    assert three.score == 3 and three.grade == "A"
    # 1점 = B 경계
    one = _grade(rvol_band="rvol_confirmed")
    assert one.score == 1 and one.grade == "B" and one.risk_multiplier == 1.0
    # 음수 = C (downtrend + 추격)
    neg = grade_entry(
        _cand(engine_votes=("STOCK_TREND_DOWNTREND",)),
        entry_price=74500.0, trigger_level=72000.0, rvol_band=None,
    )
    assert neg.score == -2 and neg.grade == "C" and neg.risk_multiplier == 0.5


def test_params_validation():
    with pytest.raises(ValueError):
        ConvictionParams(grade_a_min=1, grade_b_min=1)  # a <= b
    with pytest.raises(ValueError):
        ConvictionParams(risk_mult_a=0.5, risk_mult_b=1.0)  # 단조 역전
    with pytest.raises(ValueError):
        ConvictionParams(risk_mult_c=0.0)  # 0 배수 = 사실상 차단(등급=사이즈 tier 원칙 위반)
    with pytest.raises(ValueError):
        ConvictionParams(extension_bonus_max_pct=3.0, extension_penalty_min_pct=2.0)


def test_env_tunable_thresholds():
    p = ConvictionParams(grade_a_min=2, grade_b_min=1, risk_mult_a=2.0)
    g = grade_entry(
        _cand(support_zone_count=2, engine_votes=("STOCK_TREND_UPTREND",)),
        entry_price=72000.0, trigger_level=None, rvol_band=None, params=p,
    )
    assert g.score == 2 and g.grade == "A" and g.risk_multiplier == 2.0


# ----------------------------------------------------------------- shadow parity·측정 축
def test_shadow_entry_scales_qty_by_risk_multiplier(tmp_path):
    # legacy nominal 경로: budget 100k·psr 2000 → full 50주, mult 0.5 → 25주(예산에만 곱·stop 불변)
    import json
    from datetime import UTC, datetime

    from stockbot.app.runtime.shadow_lifecycle import ShadowBook
    from stockbot.learning.exit_attribution import trade_event_partition_paths
    from stockbot.shared.contracts.feed_models import PriceSnapshot

    now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    snap = PriceSnapshot(symbol="005930", ts_iso="2026-06-26T01:00:00+00:00", price=72000.0)
    meta = {"grade": "C", "score": 0, "risk_multiplier": 0.5,
            "inputs": {"confluence": 0, "rvol": 0, "trend": 0, "extension": 0, "regime": 0}}
    book = ShadowBook(tmp_path, run_id="counterfactual-20260626010000-conv")
    assert book.consider_entry(
        _cand(), snap, would_trigger=True, now=now, risk_multiplier=0.5, conviction=meta,
    )
    pos = _pos(book, "005930").position
    assert pos.qty_initial == 25 and pos.initial_stop == 70000.0  # stop 기하 불변
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    snap_ev = next(e for e in events if e["event_type"] == "ENTRY_SNAPSHOT")
    conv = snap_ev["payload"]["feature_snapshot"]["conviction"]
    assert conv["grade"] == "C" and conv["risk_multiplier"] == 0.5


def test_grade_cohort_axis_composite_key():
    from stockbot.learning.trade_journal_cohort import build_cohort_stats
    from stockbot.shared.contracts.trade_journal import (
        ClosedOutcome,
        ClosedTrade,
        EntrySnapshot,
        ExitReason,
        ExitTier,
        Market,
        TradeSide,
        TradeStatus,
    )
    from stockbot.shared.quant.trade_attribution import PnlAttribution

    def _trade(setup, grade, r, idx):
        entry = EntrySnapshot(
            trade_id=f"g-{setup}-{grade}-{idx}", symbol="000001", market=Market.KOSPI,
            side=TradeSide.LONG, entry_decision_ts="2026-01-01T09:00:00+09:00",
            target_qty=10, entry_avg_fill_price_krw=1000.0, initial_stop_price_krw=950.0,
            initial_risk_per_share_krw=50.0, setup_archetype=setup,
            feature_snapshot={"conviction": {"grade": grade}} if grade else {},
        )
        pnl = PnlAttribution(realized_r_multiple=r)
        outcome = ClosedOutcome(exit_reason=ExitReason.TRAILING_STOP_HIT,
                                exit_tier=ExitTier.FINAL, closed_qty=10, pnl=pnl)
        return ClosedTrade(entry=entry, status=TradeStatus.CLOSED, outcome=outcome)

    trades = [
        _trade("INTRADAY_ORB", "A", 2.0, 0), _trade("INTRADAY_ORB", "A", 1.0, 1),
        _trade("INTRADAY_ORB", "C", -0.5, 2), _trade("INTRADAY_ORB", None, 9.9, 3),
    ]
    by_grade = {s.setup_archetype: s for s in build_cohort_stats(trades, shrinkage_k=0.0, by_grade=True)}
    assert by_grade["INTRADAY_ORB|grade=A"].n == 2
    assert by_grade["INTRADAY_ORB|grade=C"].n == 1
    assert "INTRADAY_ORB|grade=None" not in by_grade  # 등급 미스탬프 = grade 축 제외(부재 날조 금지)
    # 기본 축은 불변(등급 무관 4건 전부)
    base = {s.setup_archetype: s for s in build_cohort_stats(trades, shrinkage_k=0.0)}
    assert base["INTRADAY_ORB"].n == 4


# ----------------------------------------------------------------- deep-review r1 보강 테스트
def test_trend_tag_literals_match_producer():
    # 드리프트 가드: conviction 소비 리터럴 == trend_state 생산 f-string(STOCK_TREND_{state.upper()}).
    from stockbot.entry.conviction import _TAG_TREND_DOWN, _TAG_TREND_UP
    from stockbot.strategies.signals.specialists.trend_state import TrendState

    assert f"STOCK_TREND_{TrendState.UPTREND.value.upper()}" == _TAG_TREND_UP
    assert f"STOCK_TREND_{TrendState.DOWNTREND.value.upper()}" == _TAG_TREND_DOWN


def test_realized_vol_computation():
    from stockbot.markets.kr.market_context.kospi_regime import compute_kospi_regime

    # 상수 1% 일수익률 20개 → 표본표준편차 0 → 연율화 0%
    closes = [100.0 * (1.01 ** i) for i in range(21)]
    reg = compute_kospi_regime(closes, window=20)
    assert reg is not None and reg.realized_vol_annual_pct == pytest.approx(0.0, abs=1e-9)
    # 교대 +2%/-2% → 일변동 ~2% → 연율화 ~32% 근방(정확값 아님·양수·유한만 핀)
    closes2 = [100.0]
    for i in range(20):
        closes2.append(closes2[-1] * (1.02 if i % 2 == 0 else 0.98))
    reg2 = compute_kospi_regime(closes2, window=20)
    assert reg2 is not None and reg2.realized_vol_annual_pct is not None
    assert 20.0 < reg2.realized_vol_annual_pct < 45.0


def test_chain_clamp_floor_branch():
    from stockbot.entry.conviction import context_multipliers

    c = _grade()  # C급 0.5x
    # 0.5 x vol 0.5 x bear-breakout 0.6 = 0.15 → floor 0.25 클램프
    floored = context_multipliers(
        c, playbook="INTRADAY_ORB", kospi_regime_state="bear", realized_vol_annual_pct=24.0,
    )
    assert floored.final_multiplier == 0.25


def test_sideways_regime_floor_enforced():
    from stockbot.entry.conviction import ContextMultParams

    with pytest.raises(ValueError):
        ContextMultParams(regime_mult_sideways_breakout=0.3)


def test_env_loader_key_names():
    # env 키 오타 = 조용한 기본값 → 키 철자 자체를 핀(로더가 실제로 읽는 키).
    from stockbot.entry.conviction import load_context_mult_params, load_conviction_params

    class _S:
        def __init__(self, d):
            self._d = d
        def get_int(self, k, default):
            return int(self._d.get(k, default))
        def get_float(self, k, default):
            return float(self._d.get(k, default))

    cp = load_conviction_params(_S({
        "CONVICTION_GRADE_A_MIN": 2, "CONVICTION_GRADE_B_MIN": 1,
        "GRADE_RISK_MULT_A": 1.2, "GRADE_RISK_MULT_B": 0.9, "GRADE_RISK_MULT_C": 0.6,
        "CONVICTION_CONFLUENCE_MIN": 3,
        "CONVICTION_EXT_BONUS_MAX_PCT": 0.8, "CONVICTION_EXT_PENALTY_MIN_PCT": 3.0,
    }))
    assert (cp.grade_a_min, cp.risk_mult_a, cp.confluence_min_count) == (2, 1.2, 3)
    xp = load_context_mult_params(_S({
        "VOL_TARGET_ANNUAL_PCT": 10.0, "VOL_MULT_LO": 0.6, "VOL_MULT_HI": 1.4,
        "REGIME_MULT_BEAR_BREAKOUT": 0.7, "REGIME_MULT_SIDEWAYS_BREAKOUT": 0.9,
        "SIZING_MULT_CLAMP_LO": 0.3, "SIZING_MULT_CLAMP_HI": 1.8,
    }))
    assert (xp.vol_target_annual_pct, xp.regime_mult_bear_breakout, xp.chain_clamp_hi) == (10.0, 0.7, 1.8)


def test_shadow_sizer_path_scales_qty_by_multiplier(tmp_path):
    # sizer 경로(2.6-④)에서도 배수가 qty에만: mult 0.5 → risk 100k→50k → qty 반감·stop 동일.
    from datetime import UTC, datetime

    from stockbot.app.runtime.shadow_lifecycle import ShadowBook
    from stockbot.shared.contracts.feed_models import PriceSnapshot
    from stockbot.shared.quant.risk_sizer import SizingParams
    from stockbot.shared.utils.time_utils import market_trading_date

    now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    snap = PriceSnapshot(symbol="005930", ts_iso="2026-06-26T01:00:00+00:00", price=72000.0)

    def _book(sub):
        return ShadowBook(
            tmp_path / sub, run_id="counterfactual-20260626010000-szr",
            sizing_params=SizingParams(), session_date=market_trading_date("KR", now),
        )

    # P0-4: micro tier(2.5xATR) 라 atr=1000 이면 stop 3.47% > DAY 3% 상한에 걸려 진입 REJECT.
    # 이 테스트는 sizing 배수만 검증(손절폭 게이트와 무관) → atr=800(stop 2.78% < 3%)으로 상한 회피.
    full = _book("full")
    assert full.consider_entry(_cand(), snap, would_trigger=True, now=now, atr=800.0)
    half = _book("half")
    assert half.consider_entry(
        _cand(), snap, would_trigger=True, now=now, atr=800.0, risk_multiplier=0.5,
    )
    fp, hp = _pos(full, "005930").position, _pos(half, "005930").position
    assert fp.initial_stop == hp.initial_stop  # stop 기하 불변
    assert 0 < hp.qty_initial < fp.qty_initial  # 예산만 축소


# ----------------------------------------------------------------- S0D-D0: 구조 스톱 shadow 통합
def test_shadow_orb_uses_structure_stop_from_orb_low(tmp_path):
    # ORB 후보(orb_low=70000·진입 72000·ATR 300) → 구조 스톱: min(70000-0.4*300, 72000-0.3*300)
    # = min(69880, 71910) = 69880. sizer-injected ShadowBook 이 structure_stop 을 실제로 씀.
    import json
    from datetime import UTC, datetime

    from stockbot.app.runtime.shadow_lifecycle import ShadowBook
    from stockbot.learning.exit_attribution import trade_event_partition_paths
    from stockbot.shared.contracts.feed_models import PriceSnapshot
    from stockbot.shared.quant.risk_sizer import SizingParams
    from stockbot.shared.utils.time_utils import market_trading_date

    now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    cand = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, orb_low=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=68000.0, scenario_target=80000.0,
    )
    snap = PriceSnapshot(symbol="005930", ts_iso="2026-06-26T01:00:00+00:00", price=72000.0)
    book = ShadowBook(
        tmp_path, run_id="counterfactual-20260626010000-struct",
        sizing_params=SizingParams(), session_date=market_trading_date("KR", now),
    )
    # observe 가 resolve_stop_source_level 로 계산해 넘기는 값 = orb_low = 70000.
    assert book.consider_entry(
        cand, snap, would_trigger=True, now=now, atr=300.0, structure_stop=70000.0,
    )
    pos = _pos(book, "005930").position
    # 진입은 slippage 없음(apply_slippage 기본 off) → 72000. stop = 69880(구조 기준·scenario_stop 아님).
    assert pos.initial_stop == 69_880.0
    # provenance 측정축
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    snap_ev = next(e for e in events if e["event_type"] == "ENTRY_SNAPSHOT")
    assert snap_ev["payload"]["feature_snapshot"]["stop_basis"] == "structure"


# ----------------------------------------------------------------- I5 과열도(RSI) 사이징 배수
def test_overheat_mult_rsi():
    from stockbot.entry.conviction import context_multipliers
    b = _grade(rvol_band="rvol_confirmed")  # B급 1.0x

    def _oh(rsi):
        return context_multipliers(
            b, playbook=None, kospi_regime_state=None, realized_vol_annual_pct=None, rsi_14=rsi,
        ).overheat_mult

    assert _oh(None) == 1.0            # 부재=중립
    assert _oh(65.0) == 1.0            # start(70) 미만=중립
    assert _oh(70.0) == 1.0            # 경계=중립
    assert _oh(85.0) == pytest.approx(0.6)   # full=floor
    assert _oh(95.0) == pytest.approx(0.6)   # full 초과=floor(클램프)
    # 중간(77.5 = start~full 중앙) = 1.0 - 0.5*(1-0.6) = 0.8
    assert _oh(77.5) == pytest.approx(0.8)


def test_overheat_mult_folds_into_final():
    from stockbot.entry.conviction import context_multipliers
    a = _grade(_cand(support_zone_count=2,
                     engine_votes=("STOCK_TREND_UPTREND", "SECTOR_LEADING")))  # A급 1.5x
    # 과매수(RSI 85) → overheat 0.6 → final = clamp(1.5*1*1*0.6)=0.9(과열 진입 축소)
    m = context_multipliers(a, playbook=None, kospi_regime_state=None,
                            realized_vol_annual_pct=None, rsi_14=85.0)
    assert m.overheat_mult == pytest.approx(0.6)
    assert m.final_multiplier == pytest.approx(0.9)


def test_overheat_params_validation():
    from stockbot.entry.conviction import ContextMultParams
    with pytest.raises(ValueError):
        ContextMultParams(rsi_overheat_start=85.0, rsi_overheat_full=70.0)  # start >= full
    with pytest.raises(ValueError):
        ContextMultParams(overheat_mult_floor=0.0)   # 0 = 차단
    with pytest.raises(ValueError):
        ContextMultParams(overheat_mult_floor=1.5)   # >1 = 과열이 확대(모순)
