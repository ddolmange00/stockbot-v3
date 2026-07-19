"""SH-7.4 Tier-1 승격 리포트 verdict 검증.

base ClosedTrade 하나를 E2E 로 생성한 뒤 dataclasses.replace 로 코호트를 합성해 각 verdict 경로를
정확히 친다(30+ 를 E2E 로 굴리지 않고 net_r/gross/date 를 결정론 제어). None ≠ PASS·표본부족=
INSUFFICIENT·정렬 소유가 핵심 락.
"""
from __future__ import annotations

import dataclasses as dc
from datetime import UTC, datetime

from trade.infra.runtime.shadow_lifecycle import ShadowBook
from trade.learn.measurement.promotion_report import (
    DEFAULT_TIER1,
    build_promotion_report,
)
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from trade.shared.contracts.feed_models import PriceSnapshot

_TS = "2026-06-27T01:00:00+00:00"
_NOW = datetime(2026, 6, 27, 1, 0, 0, tzinfo=UTC)
_NOTIONAL = 72000.0 * 50  # base entry_avg_fill x closed_qty (gross% 역산용)


def _base_trade(tmp_path):
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    book = ShadowBook(log_dir, run_id="counterfactual-20260627010000-ab12")
    cand = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=70000.0,
    )
    book.consider_entry(cand, PriceSnapshot(symbol="005930", ts_iso=_TS, price=72000.0),
                        would_trigger=True, now=_NOW)
    book.consider_manage("005930", PriceSnapshot(symbol="005930", ts_iso=_TS, price=69000.0), now=_NOW)
    from trade.learn.measurement.shadow_trade_summary import load_shadow_closed_trades
    return load_shadow_closed_trades(log_dir)[0]


def _mk(base, *, r, gross_pct, tid, date, strip_net=False, strip_gross=False):
    """base 를 net_r=r·gross%=gross_pct 로 변형(gross_pnl = gross_pct% x notional). strip=필드 제거."""
    gross_pnl = None if strip_gross else gross_pct / 100.0 * _NOTIONAL
    net = None if strip_net else r
    p = dc.replace(base.outcome.pnl, realized_r_multiple=net, realized_gross_pnl_krw=gross_pnl)
    e = dc.replace(base.entry, trade_id=tid, entry_decision_ts=f"{date}T01:00:00+00:00")
    return dc.replace(base, entry=e, outcome=dc.replace(base.outcome, pnl=p))


def _cohort(base, specs):
    """specs = [(r, gross_pct), ...] → 각기 다른 trade_id·날짜(15+ 분산)로 코호트."""
    out = []
    for i, (r, g) in enumerate(specs):
        day = 1 + (i % 20)  # 20 distinct dates → 진입일 게이트 통과
        out.append(_mk(base, r=r, gross_pct=g, tid=f"T{i:03d}", date=f"2026-06-{day:02d}"))
    return out


def test_below_sample_floor_is_insufficient_not_fail(tmp_path):
    """표본 < 30 → 종합 INSUFFICIENT(FAIL 아님). 작은 표본의 다른 verdict 로 승격/탈락 안 시킴."""
    base = _base_trade(tmp_path)
    rep = build_promotion_report(_cohort(base, [(0.5, 1.0), (-0.5, -0.8), (0.8, 1.2)]))
    assert rep.n_closed == 3
    assert rep.overall == "INSUFFICIENT"
    sample = next(c for c in rep.criteria if c.name.startswith("표본"))
    assert sample.verdict == "INSUFFICIENT"   # FAIL 아님


def test_healthy_cohort_passes(tmp_path):
    """건강한 코호트(양의 기대값·분산·낮은 편중) → 전 기준 PASS → 종합 PASS."""
    base = _base_trade(tmp_path)
    # 20승(r=+0.8·gross +1.2%) + 10패(r=-0.5·gross -0.8%) 교차 배치(연속손실 억제)
    specs = []
    for i in range(30):
        specs.append((0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8))  # 2/3 승
    rep = build_promotion_report(_cohort(base, specs))
    assert rep.n_closed == 30
    fails = [c.name for c in rep.criteria if c.verdict == "FAIL"]
    insuff = [c.name for c in rep.criteria if c.verdict == "INSUFFICIENT"]
    assert not fails, f"unexpected FAIL: {fails}"
    assert not insuff, f"unexpected INSUFFICIENT: {insuff}"
    assert rep.overall == "PASS"


def test_negative_expectancy_fails_on_sufficient_sample(tmp_path):
    """표본 충분 + net expectancy < 0 → net expectancy FAIL → 종합 FAIL."""
    base = _base_trade(tmp_path)
    specs = [(-0.5, -0.8) if i % 3 != 2 else (0.8, 1.2) for i in range(30)]  # 손실 우세
    rep = build_promotion_report(_cohort(base, specs))
    assert rep.n_closed == 30
    ne = next(c for c in rep.criteria if c.name.startswith("net expectancy"))
    assert ne.verdict == "FAIL"
    assert rep.overall == "FAIL"


def test_missing_gross_makes_cushion_insufficient_not_pass(tmp_path):
    """gross% 하나라도 미상 → cost_cushion INSUFFICIENT(절대 PASS 아님·None≠PASS)."""
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8) for i in range(30)]
    trades = _cohort(base, specs)
    trades[5] = _mk(base, r=0.8, gross_pct=0.0, tid="Tbad", date="2026-06-10", strip_gross=True)
    rep = build_promotion_report(trades)
    cushion = next(c for c in rep.criteria if c.name.startswith("회전"))
    assert cushion.verdict == "INSUFFICIENT"


def test_legacy_net_missing_is_excluded_and_counted(tmp_path):
    """net 없는(legacy) 청산은 판정에서 정직 제외 + excluded_incomplete 카운트."""
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) for _ in range(30)]
    trades = _cohort(base, specs)
    trades.append(_mk(base, r=0.0, gross_pct=0.0, tid="Tlegacy", date="2026-06-15", strip_net=True))
    rep = build_promotion_report(trades)
    assert rep.n_closed == 30            # net 있는 것만 판정
    assert rep.excluded_incomplete == 1  # legacy 1건 제외 카운트


def test_report_owns_chronological_ordering(tmp_path):
    """MDD/streak 는 순서 의존 — 셔플 입력이든 시간순 입력이든 리포트가 정렬을 소유해 동일 결과."""
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 4 else (-0.6, -1.0) for i in range(30)]
    ordered = _cohort(base, specs)
    shuffled = list(reversed(ordered))
    r1 = build_promotion_report(ordered)
    r2 = build_promotion_report(shuffled)
    assert r1.measures["net_r_drawdown"] == r2.measures["net_r_drawdown"]
    assert r1.overall == r2.overall


def test_default_config_is_owner_values():
    """config 기본값 = owner 2026-07-20 결정(회귀 락)."""
    c = DEFAULT_TIER1
    assert c.min_closed_n == 30 and c.min_entry_days == 15
    assert c.min_net_expectancy_r == 0.0 and c.max_mdd_ratio == 1.5
    assert c.max_positive_dominance == 0.50 and c.min_cost_cushion == 2.0
