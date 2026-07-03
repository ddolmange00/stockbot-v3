"""trade_journal_cohort (flow/10 ④) — setup_archetype별 net-R 기술통계 집계기."""

from __future__ import annotations

import pytest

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
from engine.shared.quant.trade_journal_cohort import CohortStats, build_cohort_stats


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
        "sqn", "profit_factor", "payoff_ratio", "net_r_total",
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
