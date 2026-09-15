"""flow/13 S00 P2-1 · STR-17 — graded conviction 결정론 3축 점수 분기표 (원칙 H).

축: **playbook_tier**(0/+1/+2 — 셋업 질 단일 창구) / rvol(0/+1) / extension(0/-1).
구 6축의 confluence·trend·sector 는 플레이북 채점 축과 같은 사실이라 삭제됐다(이중계상).
부재=0점(honest-absent)·등급 경계(A>=3 / B 1~2 / C<=0)·배수 단조(A>=B>=C)·전략별 오버라이드·
params 검증.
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
    playbook: str = "SWING_BREAKOUT",
    support_zone_count: int | None = None,
    engine_votes: tuple = (),
    playbook_score: float | None = None,
) -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(
            orb_high=72000.0, support=70000.0, resistance=80000.0,
            support_zone_lo=69500.0 if support_zone_count else None,
            support_zone_hi=70000.0 if support_zone_count else None,
            support_zone_count=support_zone_count,
        ),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=engine_votes,
        playbook_score=playbook_score,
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
    # playbook_score 부재(구파일·채점 불가) = 0점(honest-absent·벌점 아님).
    assert g.inputs == {"playbook_tier": 0, "rvol": 0, "extension": 0}


# ----------------------------------------------------------------- 축별 분기
def test_setup_quality_enters_only_through_the_playbook_tier():
    """구 confluence/trend/sector 축은 플레이북 채점 축(지지두께·추세·주도력)과 같은 사실이라
    같은 셋업 질이 두 번 계상됐다 — 이제 창구가 ``playbook_tier`` 하나다."""
    rich = _cand(
        support_zone_count=3,
        engine_votes=("STOCK_TREND_UPTREND", "SECTOR_LEADING"),
    )
    g = _grade(rich)
    assert set(g.inputs) == {"playbook_tier", "rvol", "extension"}
    assert g.score == 0 and g.grade == "C"   # 채점 점수 없이 셋업 태그만으로는 등급이 오르지 않는다


def test_rvol_axis():
    assert _grade(rvol_band="rvol_confirmed").inputs["rvol"] == 1
    assert _grade(rvol_band="rvol_soft_zone").inputs["rvol"] == 0
    assert _grade(rvol_band=None).inputs["rvol"] == 0


def test_playbook_tier_axis():
    """0 / +1(컷 이상) / +2(tier2 이상). 컷은 스캔 등급 커널과 **같은 값**을 읽는다."""
    from stockbot.shared.quant.candidate_grade import playbook_score_cut

    cut_ = playbook_score_cut()
    tier2 = ConvictionParams().playbook_tier2_min
    assert _grade(_cand(playbook_score=cut_ - 0.01)).inputs["playbook_tier"] == 0
    assert _grade(_cand(playbook_score=cut_)).inputs["playbook_tier"] == 1
    assert _grade(_cand(playbook_score=tier2 - 0.01)).inputs["playbook_tier"] == 1
    assert _grade(_cand(playbook_score=tier2)).inputs["playbook_tier"] == 2
    assert _grade(_cand(playbook_score=100.0)).inputs["playbook_tier"] == 2
    # 결측(채점 불가·구파일)은 0점이지 벌점이 아니다 — 총합이 음수로 가지 않는다.
    assert _grade(_cand(playbook_score=None)).inputs["playbook_tier"] == 0


def test_extension_axis():
    # 트리거 72000: 74500 = +3.47% > 2.5% → -1. 그 밖은 0(보너스 축 없음 — 근접은 채점 축 소관).
    assert _grade(entry_price=74500.0, trigger_level=72000.0).inputs["extension"] == -1
    assert _grade(entry_price=72500.0, trigger_level=72000.0).inputs["extension"] == 0
    assert _grade(entry_price=73200.0, trigger_level=72000.0).inputs["extension"] == 0
    assert _grade(entry_price=72500.0, trigger_level=None).inputs["extension"] == 0
    assert _grade(entry_price=72500.0, trigger_level=0.0).inputs["extension"] == 0


# ----------------------------------------------------------------- 등급 경계·배수
def test_grade_boundaries_and_multipliers():
    # 만점 3 = playbook_tier 2 + rvol 1 (추격 아님) → A
    full = grade_entry(
        _cand(playbook_score=90.0),
        entry_price=72100.0, trigger_level=72000.0, rvol_band="rvol_confirmed",
    )
    assert full.score == 3 and full.grade == "A" and full.risk_multiplier == 1.5
    # 같은 후보라도 **추격 진입**이면 -1 → 2점 = B (자리 나쁜 A 를 A 로 사지 않는다)
    chased = grade_entry(
        _cand(playbook_score=90.0),
        entry_price=74500.0, trigger_level=72000.0, rvol_band="rvol_confirmed",
    )
    assert chased.score == 2 and chased.grade == "B"
    # 1점 = B 경계
    one = _grade(rvol_band="rvol_confirmed")
    assert one.score == 1 and one.grade == "B" and one.risk_multiplier == 1.0
    # 음수 = C (채점 미달 + 추격)
    neg = grade_entry(
        _cand(playbook_score=10.0),
        entry_price=74500.0, trigger_level=72000.0, rvol_band=None,
    )
    assert neg.score == -1 and neg.grade == "C" and neg.risk_multiplier == 0.5


def test_params_validation():
    with pytest.raises(ValueError):
        ConvictionParams(grade_a_min=1, grade_b_min=1)  # a <= b
    with pytest.raises(ValueError):
        ConvictionParams(risk_mult_a=0.5, risk_mult_b=1.0)  # 단조 역전
    with pytest.raises(ValueError):
        ConvictionParams(risk_mult_c=0.0)  # 0 배수 = 사실상 차단(등급=사이즈 tier 원칙 위반)
    with pytest.raises(ValueError):
        ConvictionParams(extension_penalty_min_pct=0.0)
    with pytest.raises(ValueError):
        ConvictionParams(playbook_tier2_min=120.0)     # 0~100 밖
    with pytest.raises(ValueError):
        ConvictionParams(playbook_tier2_min=10.0)      # tier1 컷(50)보다 낮음 = 등급 역전


def test_env_tunable_thresholds():
    p = ConvictionParams(grade_a_min=2, grade_b_min=1, risk_mult_a=2.0)
    g = grade_entry(
        _cand(playbook_score=90.0),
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
            "inputs": {"playbook_tier": 0, "rvol": 0, "extension": 0}}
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
        _trade("SWING_BREAKOUT", "A", 2.0, 0), _trade("SWING_BREAKOUT", "A", 1.0, 1),
        _trade("SWING_BREAKOUT", "C", -0.5, 2), _trade("SWING_BREAKOUT", None, 9.9, 3),
    ]
    by_grade = {s.setup_archetype: s for s in build_cohort_stats(trades, shrinkage_k=0.0, by_grade=True)}
    assert by_grade["SWING_BREAKOUT|grade=A"].n == 2
    assert by_grade["SWING_BREAKOUT|grade=C"].n == 1
    assert "SWING_BREAKOUT|grade=None" not in by_grade  # 등급 미스탬프 = grade 축 제외(부재 날조 금지)
    # 기본 축은 불변(등급 무관 4건 전부)
    base = {s.setup_archetype: s for s in build_cohort_stats(trades, shrinkage_k=0.0)}
    assert base["SWING_BREAKOUT"].n == 4


# ----------------------------------------------------------------- deep-review r1 보강 테스트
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


def test_env_loader_key_names():
    # env 키 오타 = 조용한 기본값 → 키 철자 자체를 핀(로더가 실제로 읽는 키).
    # STR-3/STR-14: 사이징 곱수 env 는 ``risk_sizer.load_size_mult_params`` 가 소유한다.
    from stockbot.entry.conviction import load_conviction_params
    from stockbot.shared.quant.risk_sizer import load_size_mult_params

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
        "CONVICTION_PLAYBOOK_TIER2_MIN": 80.0, "CONVICTION_EXT_PENALTY_MIN_PCT": 3.0,
    }))
    assert (cp.grade_a_min, cp.risk_mult_a, cp.playbook_tier2_min) == (2, 1.2, 80.0)
    assert cp.extension_penalty_min_pct == 3.0
    xp = load_size_mult_params(_S({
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
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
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


# I5 과열도(RSI)·레짐·vol-targeting 사이징 배수는 STR-14 로 ``shared/quant/risk_sizer.
# final_size_multiplier`` 단일 함수가 소유한다 — 그 축의 계약 테스트는
# ``tests/unit/test_s3a_sizing_and_holding_limit.py`` 가 갖는다(여기 있던 4종은 그리로 이관).


# ------------------------------------------------- STR-17 플레이북 점수 축
def test_playbook_tier_lifts_the_grade_and_therefore_the_risk_multiplier():
    """셋업 질이 사이징에 닿는 유일한 경로 = 등급 -> risk_multiplier(별도 곱수 없음)."""
    mid = _grade(_cand(playbook_score=60.0), rvol_band="rvol_confirmed")
    top = _grade(_cand(playbook_score=90.0), rvol_band="rvol_confirmed")
    assert mid.score == 2 and mid.grade == "B" and mid.risk_multiplier == 1.0
    assert top.score == 3 and top.grade == "A" and top.risk_multiplier == 1.5
