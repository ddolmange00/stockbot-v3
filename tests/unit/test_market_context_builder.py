"""market_context_builder (flow/03 Slice C) — breadth → MarketContext 구조화."""

import datetime

from trade.observe.market_context.market_breadth import MarketBreadthSnapshot
from trade.observe.market_context.market_context_builder import build_market_context
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.contracts.market_context import MarketContext
from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay


def _snap(health="STRONG", adr=2.5, conc=20.0) -> MarketBreadthSnapshot:
    return MarketBreadthSnapshot(
        advance_count=600,
        decline_count=240,
        unchanged_count=60,
        advance_decline_ratio=adr,
        top_n_concentration_pct=conc,
        member_count=900,
        health=health,
        is_bullish=(health == "STRONG"),
        is_bearish=(health in ("WEAK", "DETERIORATING")),
    )


def test_strong_breadth_to_broad_strength():
    mc = build_market_context(_snap("STRONG", 2.5), "2026-06-20", "t")
    assert mc.kospi.breadth_state == "broad_strength"
    assert mc.kospi.advance_decline_ratio == 2.5
    assert mc.kospi == mc.kosdaq  # 1차: board 동일 stamp (board 분리는 2단계)
    assert mc.data_sources == {"breadth": "market_breadth(KR통합)"}


def test_deteriorating_to_narrow_strength():
    mc = build_market_context(_snap("DETERIORATING", 1.0), "d", "t")
    assert mc.kospi.breadth_state == "narrow_strength"


def test_weak_to_broad_weakness():
    mc = build_market_context(_snap("WEAK", 0.5), "d", "t")
    assert mc.kospi.breadth_state == "broad_weakness"


def test_normal_breadth_state_none():
    mc = build_market_context(_snap("NORMAL", 1.5), "d", "t")
    assert mc.kospi.breadth_state is None


def test_none_breadth_honest_empty():
    # ★ provider 결손 = 미가용(data-honest), fail-open 차단.
    mc = build_market_context(None, "2026-06-20", "t")
    assert mc.kospi.microstructure == "unknown"
    assert mc.kospi.confidence == 0.0
    assert mc.kospi.breadth_state is None
    assert mc.data_sources == {}


def test_confidence_one_of_seven():
    mc = build_market_context(_snap(), "d", "t")
    assert abs(mc.kospi.confidence - 1.0 / 7) < 1e-9


def test_round_trip_serializable():
    mc = build_market_context(_snap(), "d", "t")
    assert MarketContext.from_dict(mc.to_dict()) == mc


# ── 2단계: index regime 배선 ──────────────────────────────────────────────


def _index_bars(start: float = 2000.0, step: float = 2.0, n: int = 300) -> list[DailyBar]:
    bars = []
    p = start
    for i in range(n):
        o, c = p, p + step
        hi = max(o, c) * 1.008
        lo = min(o, c) * 0.992
        d = (datetime.date(2024, 1, 1) + datetime.timedelta(days=i)).strftime("%Y%m%d")
        bars.append(DailyBar(date=d, open=o, high=hi, low=lo, close=c, volume=1_000_000.0))
        p = c
    return bars


def test_index_bars_fill_trend_vol_composite():
    bars = _index_bars()  # 꾸준한 상승추세
    mc = build_market_context(_snap("STRONG"), "d", "t", kospi_index_bars=bars, kosdaq_index_bars=bars)
    assert mc.kospi.trend_state == "bull"
    assert mc.kospi.volatility_state is not None
    assert mc.kospi.composite_regime is not None and mc.kospi.composite_regime.startswith("bull_")
    assert mc.kospi.trend_metrics is not None and "vote" in mc.kospi.trend_metrics
    assert mc.kospi.vol_metrics is not None
    assert mc.data_sources.get("index_regime") == "krx_index_ohlcv"
    assert mc.kospi.confidence > 1.0 / 7  # breadth 1 + trend/vol 2 = 3/7


def test_no_index_bars_byte_identical_to_stage1():
    # index_bars 미제공 → 1차 PR(breadth-only)과 동일 provenance (랭킹-inert)
    mc = build_market_context(_snap("STRONG", 2.5), "d", "t")
    assert mc.kospi.trend_state is None
    assert mc.kospi.volatility_state is None
    assert mc.kospi.composite_regime is None
    assert mc.kospi.trend_metrics is None
    assert mc.kospi.vol_metrics is None
    assert abs(mc.kospi.confidence - 1.0 / 7) < 1e-9
    assert "index_regime" not in mc.data_sources
    # 직렬화도 stage-1 byte-identical: 신규 metrics 필드는 None → board dict 에서 생략 (Codex MAJOR)
    d = mc.to_dict()
    assert "trend_metrics" not in d["kospi"] and "vol_metrics" not in d["kospi"]
    assert "trend_metrics" not in d["kosdaq"] and "vol_metrics" not in d["kosdaq"]


def test_index_regime_raw_provenance_round_trip():
    mc = build_market_context(_snap("STRONG"), "d", "t", kospi_index_bars=_index_bars())
    back = MarketContext.from_dict(mc.to_dict())
    assert back.kospi.trend_state == mc.kospi.trend_state
    assert back.kospi.trend_metrics == mc.kospi.trend_metrics
    assert back.kospi.vol_metrics == mc.kospi.vol_metrics
    assert back.kospi.composite_regime == mc.kospi.composite_regime
    assert back == mc


def test_board_specific_index_bars():
    up = _index_bars(2000.0, 2.0, 300)   # bull
    down = _index_bars(3000.0, -2.0, 300)  # bear
    mc = build_market_context(_snap("STRONG"), "d", "t", kospi_index_bars=up, kosdaq_index_bars=down)
    assert mc.kospi.trend_state == "bull"
    assert mc.kosdaq.trend_state == "bear"
    assert mc.kospi != mc.kosdaq


def _flow_days(foreign_last: float = 1000.0, n: int = 20) -> list[InvestorFlowDay]:
    days = []
    for i in range(n):
        f = foreign_last if i == n - 1 else 0.0
        d = (datetime.date(2024, 1, 1) + datetime.timedelta(days=i)).strftime("%Y%m%d")
        days.append(InvestorFlowDay(date=d, foreign_net=f, inst_net=0.0))
    return days


def test_flow_days_fill_kr_flow_state():
    mc = build_market_context(_snap("STRONG"), "d", "t", kospi_flow_days=_flow_days())
    assert mc.kospi.kr_flow_state == "foreign_accum"
    assert mc.kospi.foreign_net_z20 is not None and mc.kospi.foreign_net_z20 > 1.0
    assert mc.kospi.flow_metrics is not None
    assert mc.data_sources.get("investor_flow") == "krx_investor_flow"
    assert mc.kosdaq.kr_flow_state is None  # kosdaq flow 미제공 → None
    # round-trip (raw provenance 보존)
    assert MarketContext.from_dict(mc.to_dict()) == mc


# ── 다층 국면(posture) 배선 — index_bars 제공 시 board 에 posture 채움 ─────────────────────
def test_posture_populated_with_index_bars():
    mc = build_market_context(
        _snap("STRONG", 2.5), "2026-07-19", "t", kospi_index_bars=_index_bars(),
    )
    b = mc.kospi
    assert b.trend_state is not None            # 전제: 장기 분류 성립
    assert b.posture is not None                # 다층 국면 채움
    assert isinstance(b.posture_metrics, dict)
    assert set(b.posture_metrics) >= {"ret_20d_pct", "dd_from_high_60d_pct", "short_state"}


def test_posture_none_without_index_bars():
    mc = build_market_context(_snap("STRONG", 2.5), "2026-07-19", "t")
    assert mc.kospi.posture is None and mc.kospi.posture_metrics is None


# ── R3: load_board_flow_state(스냅샷 kr_flow_state 직독·mtime 캐시) ─────────────────────────
def test_load_board_flow_state(tmp_path):
    import json

    from trade.observe.market_context.market_context_builder import load_board_flow_state
    p = tmp_path / "surface_snapshot.json"
    assert load_board_flow_state(None) is None
    assert load_board_flow_state(p) is None  # 부재 = None(inert)
    p.write_text(json.dumps({"candidates": {"market_context": {
        "kospi": {"kr_flow_state": "foreign_distrib"},
        "kosdaq": {"kr_flow_state": "neutral"}}}}))
    assert load_board_flow_state(p, "kospi") == "foreign_distrib"
    assert load_board_flow_state(p, "kosdaq") == "neutral"
    p.write_text("corrupt{{{")
    assert load_board_flow_state(p) is None  # 파손 = None
