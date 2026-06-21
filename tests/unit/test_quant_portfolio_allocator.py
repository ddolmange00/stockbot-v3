"""portfolio_allocator (flow/07 ①) — cross-candidate 자본 배분 cap-dict (pure·SHADOW)."""

from __future__ import annotations

import pytest

from common.quant.portfolio_allocator import AllocationCap, AllocationPlan, allocate_portfolio


def test_passthrough_when_budget_ample():
    # equity 1M, budget 6% = 60k R, open 0 → 후보 base 그대로 passthrough
    plan = allocate_portfolio(
        equity_krw=1_000_000,
        open_risk_krw=0,
        candidate_risks=[("A", 10_000, 100_000), ("B", 10_000, 100_000)],
    )
    by = plan.by_symbol()
    assert by["A"].cap_risk_krw == pytest.approx(10_000)
    assert by["A"].cap_notional_krw == pytest.approx(100_000)
    assert "passthrough" in by["A"].reason_codes
    assert plan.throttle_mult == 1.0
    assert plan.total_budget_risk_krw == pytest.approx(60_000)


def test_budget_constrained_ranked_priority():
    # budget 60k, open 0, 후보 4*20k → 상위 3개 full(60k 소진), 4번째 0 (ranked-priority)
    plan = allocate_portfolio(
        equity_krw=1_000_000,
        open_risk_krw=0,
        candidate_risks=[
            ("A", 20_000, 200_000), ("B", 20_000, 200_000),
            ("C", 20_000, 200_000), ("D", 20_000, 200_000),
        ],
    )
    by = plan.by_symbol()
    assert by["A"].cap_risk_krw == pytest.approx(20_000)
    assert by["B"].cap_risk_krw == pytest.approx(20_000)
    assert by["C"].cap_risk_krw == pytest.approx(20_000)
    assert by["D"].cap_risk_krw == pytest.approx(0.0)
    assert "budget_constrained" in by["D"].reason_codes


def test_open_risk_reduces_budget():
    # budget 60k, open 50k → remaining 10k. 후보 20k → cap 10k 비례축소
    plan = allocate_portfolio(
        equity_krw=1_000_000,
        open_risk_krw=50_000,
        candidate_risks=[("A", 20_000, 200_000)],
    )
    by = plan.by_symbol()
    assert by["A"].cap_risk_krw == pytest.approx(10_000)
    assert by["A"].cap_notional_krw == pytest.approx(100_000)  # 10k/20k = 0.5 비례
    assert "budget_constrained" in by["A"].reason_codes


def test_drawdown_throttle_shrinks_budget():
    # drawdown < 0 → Bridgewater throttle(risk_metrics) < 1 → budget = 60k * throttle (정확값 비의존)
    plan = allocate_portfolio(
        equity_krw=1_000_000,
        open_risk_krw=0,
        candidate_risks=[("A", 5_000, 50_000)],
        signed_drawdown_frac=-0.12,
    )
    assert plan.throttle_mult < 1.0  # de-risk 적용
    assert plan.total_budget_risk_krw == pytest.approx(60_000 * plan.throttle_mult)
    by = plan.by_symbol()
    assert by["A"].cap_risk_krw == pytest.approx(5_000)  # base < budget → full passthrough
    assert "drawdown_throttle" in by["A"].reason_codes


def test_empty_candidates():
    plan = allocate_portfolio(equity_krw=1_000_000, open_risk_krw=0, candidate_risks=[])
    assert plan.caps == ()
    assert isinstance(plan, AllocationPlan)


def test_raises_bad_input():
    with pytest.raises(ValueError):
        allocate_portfolio(equity_krw=-1, open_risk_krw=0, candidate_risks=[])
    with pytest.raises(ValueError):
        allocate_portfolio(equity_krw=1e6, open_risk_krw=0, candidate_risks=[("A", float("nan"), 1.0)])
    with pytest.raises(ValueError):
        allocate_portfolio(equity_krw=1e6, open_risk_krw=0, candidate_risks=[], portfolio_risk_budget_pct=0)
    with pytest.raises(ValueError):
        allocate_portfolio(equity_krw=1e6, open_risk_krw=0, candidate_risks=[("", 1.0, 1.0)])


def test_to_dict_keys_and_shadow():
    plan = allocate_portfolio(equity_krw=1e6, open_risk_krw=0, candidate_risks=[("A", 10_000, 100_000)])
    d = plan.to_dict()
    assert set(d) == {"caps", "total_budget_risk_krw", "throttle_mult"}
    assert set(d["caps"][0]) == {"symbol", "cap_risk_krw", "cap_notional_krw", "reason_codes", "shadow_only"}
    assert plan.caps[0].shadow_only is True
    assert isinstance(plan.caps[0], AllocationCap)


def test_duplicate_symbol_raises():
    # 중복 심볼 → by_symbol() 상위 row 붕괴 차단 (Codex MAJOR)
    with pytest.raises(ValueError):
        allocate_portfolio(
            equity_krw=1e6, open_risk_krw=0,
            candidate_risks=[("A", 10_000, 100_000), ("A", 10_000, 100_000)],
        )


def test_zero_base_risk_labeled_not_passthrough():
    # base_risk 0 → cap 0·notional 0, zero_base_risk 라벨(passthrough 오라벨 금지, Codex MINOR-2)
    plan = allocate_portfolio(equity_krw=1e6, open_risk_krw=0, candidate_risks=[("A", 0.0, 100_000)])
    cap = plan.by_symbol()["A"]
    assert cap.cap_risk_krw == 0.0
    assert cap.cap_notional_krw == 0.0
    assert cap.reason_codes == ("zero_base_risk",)


def test_budget_overflow_raises():
    # 극단 finite 입력의 곱이 inf budget → fail-loud (Codex MINOR-3)
    with pytest.raises(ValueError):
        allocate_portfolio(
            equity_krw=1e308, open_risk_krw=0, candidate_risks=[], portfolio_risk_budget_pct=1e308,
        )
