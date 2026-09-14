"""portfolio_allocator (flow/07 ①) — cross-candidate 자본 배분 cap-dict (pure·SHADOW)."""

from __future__ import annotations

import pytest

from stockbot.risk.portfolio_allocator import (
    AllocationCap,
    AllocationPlan,
    LiquidityCap,
    allocate_portfolio,
    compute_liquidity_cap,
)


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
    assert "budget_passthrough" in by["A"].reason_codes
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


# ── liquidity cap ──────────────────────────────────────────────────────────


def test_liquidity_participation_capped():
    # base 10M, ADV 100M, max 1% → cap 1M (참여율 제한)
    lc = compute_liquidity_cap(10_000_000, 100_000_000, max_participation_pct=1.0)
    assert lc.capped_notional_krw == pytest.approx(1_000_000)
    assert lc.participation_ratio == pytest.approx(0.1)  # 10M/100M
    assert lc.reason_codes == ("participation_capped",)
    assert lc.impact_bps_estimate is None  # sigma 미제공


def test_liquidity_ok_under_cap():
    # base 500k < cap 1M → base 그대로
    lc = compute_liquidity_cap(500_000, 100_000_000)
    assert lc.capped_notional_krw == pytest.approx(500_000)
    assert lc.reason_codes == ("liquidity_ok",)


def test_liquidity_impact_estimate():
    lc = compute_liquidity_cap(10_000_000, 100_000_000, sigma_daily_bps=200.0)
    assert lc.impact_bps_estimate is not None and lc.impact_bps_estimate > 0


def test_liquidity_raises_bad_input():
    with pytest.raises(ValueError):
        compute_liquidity_cap(1e6, 0)  # ADV <= 0 (유동성 미정의)
    with pytest.raises(ValueError):
        compute_liquidity_cap(-1, 1e8)  # base < 0
    with pytest.raises(ValueError):
        compute_liquidity_cap(1e6, 1e8, sigma_daily_bps=float("nan"))


def test_liquidity_cap_to_dict():
    lc = compute_liquidity_cap(1e6, 1e8)
    assert set(lc.to_dict()) == {
        "capped_notional_krw", "participation_ratio", "impact_bps_estimate", "reason_codes",
    }
    assert isinstance(lc, LiquidityCap)


def test_liquidity_overflow_raises():
    # adv*(pct/100) 가 진짜 inf 면 fail-loud (Codex MINOR-1; 좌결합 우회는 막되 진짜 overflow는 raise)
    with pytest.raises(ValueError):
        compute_liquidity_cap(1e308, 1e308, max_participation_pct=1e308)


def test_liquidity_strict_reason_at_eps():
    # _EPS 이내라도 실제 capped → participation_capped (strict reason, Codex MINOR-2)
    lc = compute_liquidity_cap(1.0 + 0.5e-9, 100.0, max_participation_pct=1.0)  # cap = 1.0
    assert lc.capped_notional_krw == pytest.approx(1.0)
    assert lc.reason_codes == ("participation_capped",)


# ── allocate_portfolio x liquidity 통합 ──────────────────────────────────────


def test_allocate_with_liquidity_cap_shrinks_risk_proportionally():
    # A base_risk 10k(< budget 60k → passthrough), notional 5M. ADV 100M·1% cap = 1M < 5M →
    # cap_notional 1M, cap_risk 10k*(1M/5M)=2k 비례 축소.
    plan = allocate_portfolio(
        equity_krw=1_000_000, open_risk_krw=0,
        candidate_risks=[("A", 10_000, 5_000_000)],
        liquidity_stats={"A": 100_000_000},
    )
    cap = plan.by_symbol()["A"]
    assert cap.cap_notional_krw == pytest.approx(1_000_000)
    assert cap.cap_risk_krw == pytest.approx(2_000)
    assert "liquidity_capped" in cap.reason_codes


def test_allocate_liquidity_not_applied_under_cap():
    plan = allocate_portfolio(
        equity_krw=1_000_000, open_risk_krw=0,
        candidate_risks=[("A", 10_000, 100_000)],  # notional 100k < cap 1M
        liquidity_stats={"A": 100_000_000},
    )
    cap = plan.by_symbol()["A"]
    assert cap.cap_notional_krw == pytest.approx(100_000)
    assert "liquidity_capped" not in cap.reason_codes


def test_allocate_liquidity_missing_symbol_no_effect():
    plan = allocate_portfolio(
        equity_krw=1_000_000, open_risk_krw=0,
        candidate_risks=[("A", 10_000, 5_000_000)],
        liquidity_stats={"B": 100_000_000},  # A 미포함 → 미적용
    )
    assert "liquidity_capped" not in plan.by_symbol()["A"].reason_codes


# ── C3 배선 어댑터 (owner 승인 2026-07-12) — live/shadow 공용 단일-후보 cap ──────────────────


def test_adapter_passthrough_when_budget_free():
    """open_risk 0·dd 0·base < budget → 무변경 통과(기존 사이징 byte-parity 전제)."""
    from stockbot.risk.portfolio_allocator import allocator_cap_for_entry

    cap = allocator_cap_for_entry(
        symbol="A", base_risk_krw=10_000, base_notional_krw=1_000_000,
        equity_krw=10_000_000, open_risk_krw=0.0, drawdown_pct_magnitude=0.0,
        portfolio_risk_budget_pct=6.0,
    )
    assert cap.cap_risk_krw == pytest.approx(10_000)
    assert "budget_passthrough" in cap.reason_codes
    assert cap.shadow_only is False  # 실적용 라벨(live/shadow 공통 집행)


def test_adapter_sign_conversion_throttles_budget():
    """양수 % magnitude(+12%) → SIGNED -0.12 변환 → Bridgewater 0.70x. 변환 누락이면 throttle 무효
    (조사 item1 footgun — 이 테스트가 그 회귀를 잡는다)."""
    from stockbot.risk.portfolio_allocator import allocator_cap_for_entry

    # budget 6% of 10M = 600k; dd 12% → 버킷 -0.15(half) x0.50 = 300k. base 500k > 300k → constrained.
    cap = allocator_cap_for_entry(
        symbol="A", base_risk_krw=500_000, base_notional_krw=5_000_000,
        equity_krw=10_000_000, open_risk_krw=0.0, drawdown_pct_magnitude=12.0,
        portfolio_risk_budget_pct=6.0,
    )
    assert cap.cap_risk_krw == pytest.approx(300_000)
    assert "drawdown_throttle" in cap.reason_codes
    assert "budget_constrained" in cap.reason_codes


def test_adapter_deep_drawdown_stops_new_entries():
    """dd >= 20% → throttle 0.0 → cap 0(신규 진입 중지 — Bridgewater stop 버킷)."""
    from stockbot.risk.portfolio_allocator import allocator_cap_for_entry

    cap = allocator_cap_for_entry(
        symbol="A", base_risk_krw=10_000, base_notional_krw=1_000_000,
        equity_krw=10_000_000, open_risk_krw=0.0, drawdown_pct_magnitude=25.0,
        portfolio_risk_budget_pct=6.0,
    )
    assert cap.cap_risk_krw == 0.0


def test_adapter_open_risk_consumes_budget():
    """open_risk 가 예산을 선점 → 남은 예산으로만 cap(R2-b grow 와 결합해 순차 소진)."""
    from stockbot.risk.portfolio_allocator import allocator_cap_for_entry

    # budget 600k, open 550k → remaining 50k < base 100k → cap 50k.
    cap = allocator_cap_for_entry(
        symbol="A", base_risk_krw=100_000, base_notional_krw=2_000_000,
        equity_krw=10_000_000, open_risk_krw=550_000, drawdown_pct_magnitude=0.0,
        portfolio_risk_budget_pct=6.0,
    )
    assert cap.cap_risk_krw == pytest.approx(50_000)
    assert "budget_constrained" in cap.reason_codes


def test_adapter_nonfinite_drawdown_is_normal():
    """비유한 dd = throttle 1.0(normal) — 게이트 inert 규약 동형(날조 금지)."""
    from stockbot.risk.portfolio_allocator import allocator_cap_for_entry

    cap = allocator_cap_for_entry(
        symbol="A", base_risk_krw=10_000, base_notional_krw=1_000_000,
        equity_krw=10_000_000, open_risk_krw=0.0, drawdown_pct_magnitude=float("nan"),
        portfolio_risk_budget_pct=6.0,
    )
    assert cap.cap_risk_krw == pytest.approx(10_000)
    assert "drawdown_throttle" not in cap.reason_codes


def test_adapter_base_is_realized_risk_parity_pin():
    """S2 파리티 pin(safety-audit 2026-07-12): live/shadow 단일-진입 allocator base = **실현** risk
    (per_share_risk x qty). 사이징 예산(risk_amount_krw = equity x rpt% x mult)을 base 로 넘기면
    notional-cap binding 포지션에서 realized << budget 이라 live 만 과축소(파리티 위반). 이 테스트는
    두 소스 코드가 같은 식을 쓰는지 문자열로 pin 한다(회귀 시 여기서 fail-loud)."""
    import pathlib

    live = pathlib.Path("stockbot/app/runtime/order_loop.py").read_text(encoding="utf-8")
    shadow = pathlib.Path("stockbot/app/runtime/shadow_lifecycle.py").read_text(encoding="utf-8")
    # live: 실현 base 정의 + 어댑터에 그 base 전달
    assert "_realized_risk = sizing.per_share_risk * sizing.qty" in live
    assert "base_risk_krw=_realized_risk" in live
    assert "base_risk_krw=sizing.risk_amount_krw" not in live  # 예산-base 회귀 차단
    # shadow: 동일 실현 식(decision_price - stop = per_share_risk)
    assert "base_risk = (decision_price - stop) * qty" in shadow
