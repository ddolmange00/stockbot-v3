"""주식 대시보드 S1 — ShadowPerfReader 분석 블록(r_distribution·monthly_returns·by_setup).

표시 전용 파생(측정/order-path 무접촉). ClosedTrade 픽스처는 test_trade_journal.py 와 동일하게
1급 스키마(EntrySnapshot/ClosedOutcome/PnlAttribution)를 직접 구성 — gross R 을 정확히 통제해
bin 귀속·월 그룹핑·PF/expectancy 를 결정론으로 검증한다(ShadowBook 청산 산술 우회).
"""
from __future__ import annotations

import pytest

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
from stockbot.surface.dashboard.shadow_perf_reader import ShadowPerfReader


def _trade(
    *,
    gross_r: float,
    strategy_id: str | None = "S01",
    ts: str = "2026-01-01T09:00:00+09:00",
    holding_seconds: int | None = 3600,
    qty: int = 100,
    risk: float = 2000.0,
) -> ClosedTrade:
    """gross R 을 직접 지정 → gross_pnl = gross_r * risk * qty 역산(gross_r = pnl/(risk*qty))."""
    gross_pnl = gross_r * risk * qty
    entry = EntrySnapshot(
        trade_id=f"run1:005930:{ts}:{gross_r}",
        symbol="005930",
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts=ts,
        target_qty=qty,
        entry_avg_fill_price_krw=70000.0,
        initial_stop_price_krw=70000.0 - risk,
        initial_risk_per_share_krw=risk,
        setup_archetype="VALUE_PULLBACK",
        strategy_id=strategy_id,
    )
    outcome = ClosedOutcome(
        exit_reason=ExitReason.TRAILING_STOP_HIT,
        exit_tier=ExitTier.FINAL,
        closed_qty=qty,
        exit_avg_fill_price_krw=70000.0 + gross_r * risk,
        exit_decision_ts=ts,
        holding_seconds=holding_seconds,
        pnl=PnlAttribution(realized_gross_pnl_krw=gross_pnl),
    )
    return ClosedTrade(entry=entry, status=TradeStatus.CLOSED, outcome=outcome)


def _reader(tmp_path) -> ShadowPerfReader:
    return ShadowPerfReader(tmp_path, mode="counterfactual")


# ----------------------------------------------------------------- offline-honest
def test_offline_analytics_blocks_present_and_empty(tmp_path):
    st = _reader(tmp_path).state()
    rd = st["r_distribution"]
    assert [b["label"] for b in rd["bins"]] == [
        "≤-2R", "-2~-1R", "-1~0R", "0~1R", "1~2R", "2~3R", "≥3R",
    ]
    assert all(b["count"] == 0 and b["sum_r"] == 0.0 for b in rd["bins"])
    assert rd["mean_r"] is None and rd["n"] == 0
    assert st["monthly_returns"] == []
    assert st["by_setup"] == []


# ----------------------------------------------------------------- r_distribution
def test_r_distribution_bucketing(tmp_path):
    # +1.5R → 1~2R (경계·핵심), -0.5R → -1~0R, +2.5R → 2~3R
    closed = [_trade(gross_r=1.5), _trade(gross_r=-0.5), _trade(gross_r=2.5)]
    rd = _reader(tmp_path)._r_distribution(closed)
    by_label = {b["label"]: b for b in rd["bins"]}
    assert by_label["1~2R"]["count"] == 1 and by_label["1~2R"]["sum_r"] == pytest.approx(1.5)
    assert by_label["-1~0R"]["count"] == 1 and by_label["-1~0R"]["sum_r"] == pytest.approx(-0.5)
    assert by_label["2~3R"]["count"] == 1 and by_label["2~3R"]["sum_r"] == pytest.approx(2.5)
    assert by_label["0~1R"]["count"] == 0  # 미귀속 bin
    assert rd["n"] == 3
    assert rd["mean_r"] == pytest.approx((1.5 - 0.5 + 2.5) / 3, abs=1e-4)


def test_r_distribution_bin_edges(tmp_path):
    # 경계값: r=-2→≤-2R, r=-1→-2~-1R, r=0→0~1R, r=1→1~2R, r=3→≥3R
    closed = [_trade(gross_r=v) for v in (-2.0, -1.0, 0.0, 1.0, 3.0)]
    by_label = {b["label"]: b for b in _reader(tmp_path)._r_distribution(closed)["bins"]}
    assert by_label["≤-2R"]["count"] == 1     # r=-2
    assert by_label["-2~-1R"]["count"] == 1   # r=-1
    assert by_label["0~1R"]["count"] == 1     # r=0
    assert by_label["1~2R"]["count"] == 1     # r=1
    assert by_label["≥3R"]["count"] == 1      # r=3
    assert by_label["-1~0R"]["count"] == 0    # 미귀속(0 은 0~1R)


# ----------------------------------------------------------------- monthly_returns
def test_monthly_returns_grouping(tmp_path):
    closed = [
        _trade(gross_r=1.0, ts="2026-01-05T09:00:00+09:00"),   # 2026-01 win
        _trade(gross_r=-1.0, ts="2026-01-20T09:00:00+09:00"),  # 2026-01 loss
        _trade(gross_r=2.0, ts="2026-02-03T09:00:00+09:00"),   # 2026-02 win
    ]
    mr = _reader(tmp_path)._monthly_returns(closed)
    assert [m["month"] for m in mr] == ["2026-01", "2026-02"]  # 오름차순
    jan, feb = mr
    assert jan["count"] == 2 and jan["sum_r"] == pytest.approx(0.0)
    assert jan["win_rate"] == pytest.approx(0.5)  # 1승 1패
    assert feb["count"] == 1 and feb["sum_r"] == pytest.approx(2.0)
    assert feb["win_rate"] == pytest.approx(1.0)


def test_monthly_returns_win_rate_none_when_no_decisive(tmp_path):
    # gross 0 (무손익) 단독 → wins=losses=0 → win_rate None (0 제외 규약)
    mr = _reader(tmp_path)._monthly_returns([_trade(gross_r=0.0, ts="2026-03-01T09:00:00+09:00")])
    assert len(mr) == 1
    assert mr[0]["count"] == 1 and mr[0]["win_rate"] is None


# ----------------------------------------------------------------- by_setup
def test_by_setup_expectancy_and_pf(tmp_path):
    # S01: +2R, +1R, -1R → wins gross={2R,1R}, losses={-1R} · qty*risk=200000
    #   expectancy_r = (2+1-1)/3 = 0.6667 · PF = (2+1)/1 = 3.0 · total_r = 2.0 · win_rate = 2/3
    # S02: -0.5R 단독 → 손실만·승 0 → PF = 0.0(손실 존재하므로 None 아님·_kpis 규약)
    # S03: +1R 단독 → 손실 0 → PF None(no losses)
    closed = [
        _trade(gross_r=2.0, strategy_id="S01", holding_seconds=1200),
        _trade(gross_r=1.0, strategy_id="S01", holding_seconds=1800),
        _trade(gross_r=-1.0, strategy_id="S01", holding_seconds=600),
        _trade(gross_r=-0.5, strategy_id="S02", holding_seconds=3000),
        _trade(gross_r=1.0, strategy_id="S03", holding_seconds=900),
    ]
    rows = _reader(tmp_path)._by_setup(closed)
    assert [r["strategy_id"] for r in rows] == ["S01", "S03", "S02"]  # total_r 내림차순(2.0 > 1.0 > -0.5)
    by_id = {r["strategy_id"]: r for r in rows}
    s01, s02, s03 = by_id["S01"], by_id["S02"], by_id["S03"]
    assert s01["count"] == 3
    assert s01["win_rate"] == pytest.approx(round(2 / 3, 4))
    assert s01["expectancy_r"] == pytest.approx(round((2 + 1 - 1) / 3, 4))
    assert s01["profit_factor"] == pytest.approx(3.0)
    assert s01["total_r"] == pytest.approx(2.0)
    assert s01["avg_hold_min"] == pytest.approx(round((1200 + 1800 + 600) / 3 / 60.0, 1))
    assert s02["profit_factor"] == pytest.approx(0.0)  # 손실 존재·승 0 → 0.0 (None 아님)
    assert s02["win_rate"] == pytest.approx(0.0)
    assert s02["total_r"] == pytest.approx(-0.5)
    assert s03["profit_factor"] is None  # 손실 0 → PF None
    assert s03["win_rate"] == pytest.approx(1.0)


def test_by_setup_none_strategy_bucketed_as_unknown(tmp_path):
    rows = _reader(tmp_path)._by_setup([_trade(gross_r=1.0, strategy_id=None)])
    assert len(rows) == 1 and rows[0]["strategy_id"] == "UNKNOWN"
