"""flow/13 S00 P2-1 — graded conviction 결정론 5축 점수 분기표 (원칙 H).

축: confluence / rvol / trend / extension / regime. 부재=0점(honest-absent)·등급 경계
(A>=3 / B 1~2 / C<=0)·배수 단조(A>=B>=C)·전략별 오버라이드·params 검증.
"""
from __future__ import annotations

import pytest

from engine.entry.conviction import ConvictionParams, grade_entry
from engine.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)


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
    assert g.inputs == {"confluence": 0, "rvol": 0, "trend": 0, "extension": 0}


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


def test_extension_axis():
    # 트리거 72000: 진입 72500 = +0.69% <= 1% → +1 · 74500 = +3.47% > 2.5% → -1 · 중간 = 0
    assert _grade(entry_price=72500.0, trigger_level=72000.0).inputs["extension"] == 1
    assert _grade(entry_price=74500.0, trigger_level=72000.0).inputs["extension"] == -1
    assert _grade(entry_price=73200.0, trigger_level=72000.0).inputs["extension"] == 0
    assert _grade(entry_price=72500.0, trigger_level=None).inputs["extension"] == 0
    assert _grade(entry_price=72500.0, trigger_level=0.0).inputs["extension"] == 0


def test_context_multipliers_regime_and_vol():
    # P3: 레짐은 grade 축이 아니라 컨텍스트 연속 배수 한 곳(이중계상 금지). BREAKOUT: bear 0.6 /
    # sideways 0.8 / bull 1.0. PULLBACK/RECLAIM = 1.0(레짐 배수 중립 — 감쇠 근거는 돌파/추세 계열만).
    from engine.entry.conviction import ContextMultParams, context_multipliers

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
    assert context_multipliers(
        b, playbook="SWING_PULLBACK_BUY", kospi_regime_state="bear", realized_vol_annual_pct=None,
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

    from engine.exit_attribution import trade_event_partition_paths
    from engine.orchestration.runtime.shadow_lifecycle import ShadowBook
    from engine.shared.contracts.feed_models import PriceSnapshot

    now = datetime(2026, 6, 27, 1, 0, 0, tzinfo=UTC)
    snap = PriceSnapshot(symbol="005930", ts_iso="2026-06-27T01:00:00+00:00", price=72000.0)
    meta = {"grade": "C", "score": 0, "risk_multiplier": 0.5,
            "inputs": {"confluence": 0, "rvol": 0, "trend": 0, "extension": 0, "regime": 0}}
    book = ShadowBook(tmp_path, run_id="counterfactual-20260627010000-conv")
    assert book.consider_entry(
        _cand(), snap, would_trigger=True, now=now, risk_multiplier=0.5, conviction=meta,
    )
    pos = book.positions["005930"].position
    assert pos.qty_initial == 25 and pos.initial_stop == 70000.0  # stop 기하 불변
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    snap_ev = next(e for e in events if e["event_type"] == "ENTRY_SNAPSHOT")
    conv = snap_ev["payload"]["feature_snapshot"]["conviction"]
    assert conv["grade"] == "C" and conv["risk_multiplier"] == 0.5


def test_grade_cohort_axis_composite_key():
    from engine.shared.contracts.trade_journal import (
        ClosedOutcome,
        ClosedTrade,
        EntrySnapshot,
        ExitReason,
        ExitTier,
        Market,
        TradeSide,
        TradeStatus,
    )
    from engine.shared.quant.trade_attribution import PnlAttribution
    from engine.shared.quant.trade_journal_cohort import build_cohort_stats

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
