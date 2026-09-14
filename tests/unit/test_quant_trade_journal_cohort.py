"""trade_journal_cohort (flow/10 ④) — setup_archetype별 net-R 기술통계 집계기."""

from __future__ import annotations

import pytest

from stockbot.learning.trade_journal_cohort import (
    CohortStats,
    PriorWriteGateResult,
    build_cohort_stats,
    prior_write_gate,
)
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


def _trade(
    setup: str | None,
    r: float | None,
    *,
    idx: int = 0,
    reason: ExitReason = ExitReason.TRAILING_STOP_HIT,
    status: TradeStatus = TradeStatus.CLOSED,
) -> ClosedTrade:
    entry = EntrySnapshot(
        trade_id=f"t-{setup}-{r}-{idx}",
        symbol="000001",
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts="2026-01-01T09:00:00+09:00",
        target_qty=100,
        entry_avg_fill_price_krw=1000.0,
        initial_stop_price_krw=950.0,
        initial_risk_per_share_krw=50.0,
        setup_archetype=setup,
    )
    if status is TradeStatus.OPEN:
        return ClosedTrade(entry=entry, status=TradeStatus.OPEN, outcome=None)
    pnl = PnlAttribution(realized_r_multiple=r)
    outcome = ClosedOutcome(exit_reason=reason, exit_tier=ExitTier.FINAL, closed_qty=100, pnl=pnl)
    return ClosedTrade(entry=entry, status=TradeStatus.CLOSED, outcome=outcome)


def test_basic_cohort_stats():
    trades = [
        _trade("A", 2.0, idx=0),
        _trade("A", -1.0, idx=1),
        _trade("A", 3.0, idx=2),
        _trade("B", -1.0, idx=0),
        _trade("B", -1.0, idx=1),
    ]
    stats = build_cohort_stats(trades, shrinkage_k=0.0)  # no shrink → shrunk == mean
    by = {s.setup_archetype: s for s in stats}
    assert by["A"].n == 3
    assert by["A"].expectancy_r == pytest.approx(4 / 3)
    assert by["A"].expectancy_r_shrunk == pytest.approx(4 / 3)  # k=0
    assert by["A"].win_rate == pytest.approx(2 / 3)
    assert by["A"].net_r_total == pytest.approx(4.0)
    assert by["A"].profit_factor == pytest.approx(5.0)  # wins 2+3=5, loss |-1|=1
    assert by["A"].payoff_ratio == pytest.approx(2.5)  # mean(win)=2.5, mean(loss)=-1
    assert by["A"].sqn is not None
    assert by["B"].expectancy_r == pytest.approx(-1.0)
    assert by["B"].profit_factor == pytest.approx(0.0)  # no wins → 0/2
    assert by["B"].payoff_ratio is None  # no wins
    # 랭킹: 양수 expectancy A가 먼저
    assert [s.setup_archetype for s in stats] == ["A", "B"]


def test_shrinkage_pulls_small_cohort_toward_global():
    trades = [_trade("A", 10.0)] + [_trade("B", 0.0, idx=i) for i in range(20)]
    stats = build_cohort_stats(trades, shrinkage_k=10.0)
    by = {s.setup_archetype: s for s in stats}
    assert by["A"].expectancy_r == pytest.approx(10.0)
    # 1-표본 극단 cohort가 global(≈0.476)로 강하게 수축 → raw 10 보다 훨씬 작게
    assert by["A"].expectancy_r_shrunk < 2.0
    assert by["A"].expectancy_r_shrunk > by["B"].expectancy_r_shrunk  # 여전히 B보다는 높음


def test_eligibility_filters_pollution():
    trades = [
        _trade("A", 2.0),  # eligible
        _trade("A", 5.0, idx=9, status=TradeStatus.OPEN),  # 미청산 → 제외
        _trade("A", 5.0, idx=8, reason=ExitReason.MANUAL_OVERRIDE),  # 제외 사유
        _trade("A", 5.0, idx=7, reason=ExitReason.RISK_GOVERNOR_FLATTEN),  # 제외 사유
        _trade(None, 5.0),  # 미상 setup → 제외
    ]
    stats = build_cohort_stats(trades)
    assert len(stats) == 1
    assert stats[0].n == 1
    assert stats[0].expectancy_r == pytest.approx(2.0)


def test_missing_realized_r_excluded():
    # R 결손(pnl.realized_r_multiple None) → 표본 불가 (날조 금지)
    e = EntrySnapshot(
        trade_id="t", symbol="X", market=Market.KOSPI, side=TradeSide.LONG,
        entry_decision_ts="ts", target_qty=10, entry_avg_fill_price_krw=1000.0,
        initial_stop_price_krw=950.0, initial_risk_per_share_krw=50.0, setup_archetype="A",
    )
    oc = ClosedOutcome(exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.FINAL, closed_qty=10, pnl=PnlAttribution())
    t = ClosedTrade(entry=e, status=TradeStatus.CLOSED, outcome=oc)
    assert build_cohort_stats([t]) == []


def test_sqn_none_single_trade():
    stats = build_cohort_stats([_trade("A", 2.0)])
    assert stats[0].sqn is None  # n < 2


def test_profit_factor_all_win_none():
    stats = build_cohort_stats([_trade("A", 1.0, idx=0), _trade("A", 2.0, idx=1)])
    assert stats[0].profit_factor is None  # 손실 표본 0 → 무한대(정직 None)


def test_empty_input_returns_empty():
    assert build_cohort_stats([]) == []


def test_bad_shrinkage_k_raises():
    with pytest.raises(ValueError):
        build_cohort_stats([_trade("A", 1.0)], shrinkage_k=-1.0)


def test_cohort_stats_to_dict_round_keys():
    stats = build_cohort_stats([_trade("A", 1.0)])
    d = stats[0].to_dict()
    assert set(d) == {
        "setup_archetype", "n", "win_rate", "expectancy_r", "expectancy_r_shrunk",
        "shrinkage_effective", "ranking_key_basis", "sqn", "profit_factor",
        "payoff_ratio", "net_r_total",
    }
    assert isinstance(stats[0], CohortStats)


def test_malformed_realized_r_does_not_pollute_or_crash():
    # bool(True→1.0 오염)·str("1.0"→isfinite 크래시) realized_r 이 cohort를 깨면 안 됨 (Codex MAJOR)
    e = EntrySnapshot(
        trade_id="t", symbol="X", market=Market.KOSPI, side=TradeSide.LONG,
        entry_decision_ts="ts", target_qty=10, entry_avg_fill_price_krw=1000.0,
        initial_stop_price_krw=950.0, initial_risk_per_share_krw=50.0, setup_archetype="A",
    )

    def _ct(r_val: object) -> ClosedTrade:
        return ClosedTrade(
            entry=e,
            status=TradeStatus.CLOSED,
            outcome=ClosedOutcome(
                exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.FINAL, closed_qty=10,
                pnl=PnlAttribution(realized_r_multiple=r_val),  # type: ignore[arg-type]
            ),
        )

    assert build_cohort_stats([_ct(True), _ct("1.0")]) == []  # 둘 다 제외, 크래시 없음


def test_bool_shrinkage_k_raises():
    with pytest.raises(ValueError):
        build_cohort_stats([_trade("A", 1.0)], shrinkage_k=True)  # type: ignore[arg-type]


def _trade_with_strategy(
    setup: str | None, strategy: str | None, r: float, *, idx: int = 0
) -> ClosedTrade:
    entry = EntrySnapshot(
        trade_id=f"t-{setup}-{strategy}-{idx}",
        symbol="000001",
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts="2026-01-01T09:00:00+09:00",
        target_qty=100,
        entry_avg_fill_price_krw=1000.0,
        initial_stop_price_krw=950.0,
        initial_risk_per_share_krw=50.0,
        setup_archetype=setup,
        strategy_id=strategy,
    )
    pnl = PnlAttribution(realized_r_multiple=r)
    outcome = ClosedOutcome(
        exit_reason=ExitReason.TRAILING_STOP_HIT, exit_tier=ExitTier.FINAL, closed_qty=100, pnl=pnl
    )
    return ClosedTrade(entry=entry, status=TradeStatus.CLOSED, outcome=outcome)


def test_key_fn_default_matches_setup_archetype():
    # R1: key_fn None(기본) = 현행 setup_archetype 축과 byte-identical
    trades = [
        _trade_with_strategy("A", "S01", 2.0, idx=0),
        _trade_with_strategy("A", "S02", -1.0, idx=1),
        _trade_with_strategy("B", "S01", 1.0, idx=2),
    ]
    baseline = build_cohort_stats(trades, shrinkage_k=0.0)
    explicit = build_cohort_stats(
        trades, shrinkage_k=0.0, key_fn=lambda t: t.entry.setup_archetype
    )
    assert [c.to_dict() for c in baseline] == [c.to_dict() for c in explicit]


def test_key_fn_strategy_id_groups_and_skips_none():
    # R1: strategy_id 축 그룹핑 + strategy_id=None(구 레코드) 는 honest-skip
    trades = [
        _trade_with_strategy("A", "S01", 2.0, idx=0),
        _trade_with_strategy("B", "S01", -1.0, idx=1),  # 다른 setup, 같은 strategy → 같은 cohort
        _trade_with_strategy("A", "S02", 1.0, idx=2),
        _trade_with_strategy("A", None, 5.0, idx=3),  # strategy_id 부재 → skip
    ]
    stats = build_cohort_stats(trades, shrinkage_k=0.0, key_fn=lambda t: t.entry.strategy_id)
    by = {s.setup_archetype: s for s in stats}  # setup_archetype 필드 = generic key
    assert set(by) == {"S01", "S02"}  # None 은 축에서 제외
    assert by["S01"].n == 2  # 두 trade 합류
    assert by["S02"].n == 1


def test_key_fn_and_by_grade_mutually_exclusive():
    # R1 검수 S3-3: 축 모순 동시 지정 = fail-loud (silent-drop 차단)
    import pytest

    trades = [_trade_with_strategy("A", "S01", 2.0, idx=0)]
    with pytest.raises(ValueError, match="mutually exclusive"):
        build_cohort_stats(trades, shrinkage_k=0.0, by_grade=True, key_fn=lambda t: t.entry.strategy_id)


# ---------------------------------------------------------------------------
# CROSS_REVIEW F4: shrinkage_effective 정직 라벨 + prior_write_gate hard gate
# ---------------------------------------------------------------------------


def test_shrinkage_effective_false_when_k_zero():
    # k=0 → shrunk==mean → shrinkage 는 identity → 라벨은 raw(보정무효)
    stats = build_cohort_stats(
        [_trade("A", 2.0, idx=0), _trade("A", -1.0, idx=1)], shrinkage_k=0.0
    )
    assert stats[0].shrinkage_effective is False
    assert stats[0].to_dict()["ranking_key_basis"] == "raw(보정무효)"


def test_shrinkage_effective_false_single_cohort_identity():
    # F4 핵심: 단일 코호트 → global==mean → shrunk==mean 이라 k>0 이어도 identity.
    # n≈2 실배포(사실상 코호트 1개)에서 shrinkage 가 무력화되는 정확한 기전.
    stats = build_cohort_stats(
        [_trade("A", 2.0, idx=0), _trade("A", 2.0, idx=1)], shrinkage_k=10.0
    )
    assert stats[0].n == 2
    assert stats[0].expectancy_r_shrunk == pytest.approx(2.0)  # global==mean → 안 움직임
    assert stats[0].shrinkage_effective is False
    assert stats[0].to_dict()["ranking_key_basis"] == "raw(보정무효)"


def test_shrinkage_effective_true_small_cohort_distinct_global():
    # 소표본(n=2) + 구별되는 global(다른 코호트 존재) → shrinkage 가 실제로 움직임 → True
    trades = [_trade("A", 2.0, idx=0), _trade("A", 2.0, idx=1)] + [
        _trade("B", 0.0, idx=i) for i in range(10)
    ]
    stats = build_cohort_stats(trades, shrinkage_k=10.0)
    by = {s.setup_archetype: s for s in stats}
    assert by["A"].n == 2
    assert by["A"].shrinkage_effective is True  # prior 가중 0.83, global≠mean
    assert by["A"].expectancy_r_shrunk != pytest.approx(2.0)
    assert by["A"].to_dict()["ranking_key_basis"] == "shrunk"


def test_shrinkage_effective_boundary_n2_vs_n_much_greater_than_k():
    # identity 판정 경계: n≈2 → 보정 active(True) vs n≫k → prior 가중 소멸(False).
    # k=1 로 n>19 면 prior 가중 <0.05. 두 코호트로 global≠mean 유지(단일코호트 혼선 배제).
    small = [_trade("S", 3.0, idx=0), _trade("S", 3.0, idx=1)]  # n=2
    big = [_trade("B", 0.0, idx=i) for i in range(25)]  # n=25 ≫ k=1 → 가중 1/26≈0.038
    stats = build_cohort_stats(small + big, shrinkage_k=1.0)
    by = {s.setup_archetype: s for s in stats}
    assert by["S"].n == 2 and by["S"].shrinkage_effective is True  # 소표본 → 보정 유효
    assert by["B"].n == 25 and by["B"].shrinkage_effective is False  # n≫k → identity


def test_prior_write_gate_all_pass():
    # 3조건 충족: n>=50 ∧ 코호트>=2 ∧ top-trade 집중 <30%
    trades = [_trade("A", 1.0, idx=i) for i in range(30)] + [
        _trade("B", -1.0, idx=i) for i in range(30)
    ]
    res = prior_write_gate(trades)
    assert isinstance(res, PriorWriteGateResult)
    assert res.passed is True
    assert set(res.to_dict()) == {
        "passed", "n_closed", "n_closed_ok", "cohort_count", "disjoint_cohorts_ok",
        "top_trade_share", "top_trade_share_ok", "reasons",
    }
    assert res.n_closed == 60 and res.n_closed_ok is True
    assert res.cohort_count == 2 and res.disjoint_cohorts_ok is True
    assert res.top_trade_share == pytest.approx(1.0 / 60)  # 균일 |R| → 1/60 <0.3
    assert res.top_trade_share_ok is True
    assert res.reasons == ()


def test_prior_write_gate_fails_small_n():
    trades = [_trade("A", 1.0, idx=i) for i in range(10)] + [
        _trade("B", -1.0, idx=i) for i in range(10)
    ]
    res = prior_write_gate(trades)
    assert res.passed is False
    assert res.n_closed_ok is False
    assert any("n_closed=20" in r for r in res.reasons)


def test_prior_write_gate_fails_single_cohort():
    # n 충분해도 단일 코호트면 실패(shrinkage 구조적 identity 방어)
    trades = [_trade("A", 1.0, idx=i) for i in range(60)]
    res = prior_write_gate(trades)
    assert res.passed is False
    assert res.n_closed_ok is True  # n 은 통과
    assert res.disjoint_cohorts_ok is False
    assert res.cohort_count == 1
    assert any("disjoint_cohorts=1" in r for r in res.reasons)


def test_prior_write_gate_fails_top_trade_concentration():
    # 한 트레이드가 |R| 총량을 지배(>=30%) → 실패
    trades = (
        [_trade("A", 0.1, idx=i) for i in range(30)]
        + [_trade("B", 0.1, idx=i) for i in range(29)]
        + [_trade("B", 100.0, idx=99)]  # 지배 트레이드
    )
    res = prior_write_gate(trades)
    assert res.n_closed_ok is True and res.disjoint_cohorts_ok is True
    assert res.top_trade_share_ok is False
    assert res.top_trade_share > 0.30
    assert res.passed is False
    assert any("top_trade_share=" in r for r in res.reasons)


def test_prior_write_gate_empty_input():
    res = prior_write_gate([])
    assert res.passed is False
    assert res.n_closed == 0
    assert res.top_trade_share is None
    assert any("undefined" in r for r in res.reasons)


def test_prior_write_gate_key_fn_strategy_axis():
    # 승격 축 파라미터화: strategy_id 축 (default setup 축과 별개)
    trades = [_trade_with_strategy("A", "S01", 1.0, idx=i) for i in range(30)] + [
        _trade_with_strategy("A", "S02", -1.0, idx=i) for i in range(30)
    ]
    # setup 축(default): 전부 "A" → 단일 코호트 → 실패
    assert prior_write_gate(trades).disjoint_cohorts_ok is False
    # strategy_id 축: S01/S02 2코호트 → 통과
    res = prior_write_gate(trades, key_fn=lambda t: t.entry.strategy_id)
    assert res.cohort_count == 2 and res.disjoint_cohorts_ok is True
    assert res.passed is True
