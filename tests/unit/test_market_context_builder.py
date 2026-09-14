"""market_context_builder (flow/03 Slice C) — breadth → MarketContext 구조화."""

import datetime
from typing import ClassVar

from stockbot.market_data.market_context.market_breadth import MarketBreadthSnapshot
from stockbot.markets.kr.market_context.krx_index_history import save_cache
from stockbot.markets.kr.market_context.market_context_builder import (
    build_market_context,
    refresh_market_context_cache_fallback,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.market_context import MarketContext
from stockbot.shared.paths import index_history_cache_path, market_context_fallback_path
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay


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
    # SH-8.16: 세 축 전부 결손 = 껍데기가 아니라 "왜 비었는지" 사유를 싣는다(round-trip 보존).
    assert mc.blank_reason is not None and "레짐 미산출" in mc.blank_reason
    assert "blank_reason" in mc.to_dict()
    assert MarketContext.from_dict(mc.to_dict()) == mc


def test_blank_reason_absent_when_any_signal_present():
    # breadth 만 있어도 표시할 판이 있으므로 blank_reason=None → to_dict 에서 생략(byte-identical).
    mc = build_market_context(_snap("STRONG", 2.5), "d", "t")
    assert mc.blank_reason is None
    assert "blank_reason" not in mc.to_dict()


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
    assert mc.data_sources.get("index_regime") == "kis_index_cache(SH-8.11) / krx 폴백"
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
    mc = build_market_context(
        _snap("STRONG"), "d", "t", kospi_flow_days=_flow_days(),
        kospi_flow_source="kis",
    )
    assert mc.kospi.kr_flow_state == "foreign_accum"
    assert mc.kospi.foreign_net_z20 is not None and mc.kospi.foreign_net_z20 > 1.0
    assert mc.kospi.flow_metrics is not None
    assert mc.kospi.flow_asof_session == "2024-01-20"
    assert mc.kospi.flow_source == "kis"
    assert mc.data_sources.get("investor_flow") == "kis_market_investor(FHPTJ04040000)"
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

    from stockbot.markets.kr.market_context.market_context_builder import load_board_flow_state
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


def test_load_board_flow_state_keeps_only_the_strings_it_needs(tmp_path, monkeypatch):
    """S13 동반①: 캐시에 **파싱 dict 전체**가 아니라 보드별 상태 문자열만 남는다.

    이 함수는 문자열 하나를 쓰려고 표면 스냅샷(실측 170MB)을 읽는다. 구 구현은 파싱 결과를 통째로
    상주시켜 observe/order 두 루프가 각자 수백 MB 를 붙들었다. 판정 결과는 그대로 두고 보유물만
    줄인 것이라, 값 동등성과 재판독 0(같은 파일)을 함께 잠근다.
    """
    import json as _json

    from stockbot.markets.kr.market_context import market_context_builder as module
    from stockbot.shared.utils import atomic_json

    snapshot = tmp_path / "surface_snapshot.json"
    snapshot.write_text(_json.dumps({
        "candidates": {
            "market_context": {
                "kospi": {"kr_flow_state": "foreign_distrib"},
                "kosdaq": {"kr_flow_state": "neutral"},
            },
            "items": [{"symbol": f"{index:06d}", "payload": "x" * 64} for index in range(200)],
        },
        "chart_series": {"items": [{"bar_set_id": "bars_" + "0" * 24}]},
    }), encoding="utf-8")
    module._FLOW_CACHE.clear()

    assert module.load_board_flow_state(snapshot, "kospi") == "foreign_distrib"

    cached = module._FLOW_CACHE[str(snapshot)][1]
    assert cached == {"kospi": "foreign_distrib", "kosdaq": "neutral"}

    reads = {"count": 0}
    original = atomic_json.read_json_or_none

    def _counted(path, *args, **kwargs):
        reads["count"] += 1
        return original(path, *args, **kwargs)

    monkeypatch.setattr(atomic_json, "read_json_or_none", _counted)
    assert module.load_board_flow_state(snapshot, "kosdaq") == "neutral"
    assert module.load_board_flow_state(snapshot, "kospi") == "foreign_distrib"
    assert module.load_board_flow_state(snapshot, "unknown_board") is None
    assert reads["count"] == 0  # 같은 파일 = 재판독 0

    snapshot.write_text(_json.dumps({"candidates": {"market_context": {
        "kospi": {"kr_flow_state": "foreign_accum"},
    }}}), encoding="utf-8")
    assert module.load_board_flow_state(snapshot, "kospi") == "foreign_accum"
    assert reads["count"] == 1
    module._FLOW_CACHE.clear()


# ── SH-8.9: 스캔-비의존 시장 레짐 폴백 ────────────────────────────────────────────────────
def _write_index_cache(
    tmp_path, market: str, *, n: int = 270, start: float = 2000.0, step: float = 2.0
) -> None:
    """index_history_cache_path 형식([o,h,l,c] 캐시)으로 n 거래일치 상승추세 봉을 직접 write."""
    cache: dict[str, list[float] | None] = {}
    p = start
    for i in range(n):
        o, c = p, p + step
        hi = max(o, c) * 1.008
        lo = min(o, c) * 0.992
        d = (datetime.date(2024, 1, 1) + datetime.timedelta(days=i)).strftime("%Y%m%d")
        cache[d] = [o, hi, lo, c]
        p = c
    save_cache(index_history_cache_path(market, tmp_path), cache, idx_name=market)


def test_refresh_market_context_cache_fallback_no_cache_returns_none(tmp_path):
    """지수 캐시 자체가 없으면(warmup 전) 폴백 파일을 새로 쓰지 않고 None 반환(honest — 위조 금지)."""
    result = refresh_market_context_cache_fallback(tmp_path)
    assert result is None
    assert not market_context_fallback_path(tmp_path).exists()


def test_refresh_market_context_cache_fallback_computes_from_cache(tmp_path):
    """owner 결함 재현: 스캔이 한 번도 안 돌아도(candidate 파일 0건) 저장된 지수 캐시만으로 코스피/
    코스닥 trend/vol/composite 가 null 이 아닌 값으로 채워진다."""
    _write_index_cache(tmp_path, "KOSPI", n=270)
    _write_index_cache(tmp_path, "KOSDAQ", n=266)
    result = refresh_market_context_cache_fallback(tmp_path)
    assert result is not None
    assert result["kospi"]["trend_state"] == "bull"
    assert result["kospi"]["volatility_state"] is not None
    assert result["kospi"]["composite_regime"] is not None
    assert result["kosdaq"]["trend_state"] == "bull"
    assert result["kospi_bar_count"] == 270
    assert result["kosdaq_bar_count"] == 266
    assert result["source_fingerprint"]
    assert result["computed_at_utc"]
    # 화면 기준일은 실행한 달력 날짜가 아니라 실제 입력의 최신 완료봉이어야 한다.
    from stockbot.markets.kr.market_context.krx_index_history import load_cache
    from stockbot.shared.paths import index_history_cache_path

    newest = max(load_cache(index_history_cache_path("KOSPI", tmp_path)))
    assert result["asof_session"] == datetime.datetime.strptime(newest, "%Y%m%d").date().isoformat()
    # 파일이 실제로 영속됐고 표면이 그대로 읽을 수 있다(surface_export._load_market_context_cache_fallback).
    # JSON 왕복은 tuple(sector_leaders/theme_hot 빈 튜플)을 list 로 바꾸므로 같은 왕복을 거쳐 비교.
    import json

    on_disk = read_json_or_none(market_context_fallback_path(tmp_path))
    assert on_disk == json.loads(json.dumps(result))


def test_refresh_market_context_cache_fallback_includes_board_investor_flow(tmp_path):
    """스캔이 없어도 공통 refresh가 board provider의 KIS 시장 수급을 같은 정본에 싣는다."""
    bars = tuple(_index_bars(n=270))
    last = bars[-1].date
    flows = tuple(
        InvestorFlowDay(
            date=(datetime.datetime.strptime(last, "%Y%m%d").date()
                  - datetime.timedelta(days=19 - i)).strftime("%Y%m%d"),
            foreign_net=(1000.0 if i == 19 else 0.0),
            inst_net=0.0,
        )
        for i in range(20)
    )

    class _BoardProvider:
        provenance: ClassVar[dict[str, str]] = {"KOSPI": "kis", "KOSDAQ": "kis"}
        blank_reasons: ClassVar[dict[str, str]] = {}

        def get_index_bars(self, _board):
            return bars

        def get_investor_flow(self, _board):
            return flows

    result = refresh_market_context_cache_fallback(
        tmp_path, board_context_provider=_BoardProvider(),
    )

    assert result["kospi"]["kr_flow_state"] == "foreign_accum"
    assert result["kospi"]["flow_source"] == "kis"
    assert result["kospi"]["flow_asof_session"] == datetime.datetime.strptime(
        last, "%Y%m%d",
    ).date().isoformat()
    assert result["data_sources"]["investor_flow"] == (
        "kis_market_investor(FHPTJ04040000)"
    )
    assert "flow:" in result["source_fingerprint"]


def test_refresh_market_context_cache_fallback_below_min_bars_honest_none_state(tmp_path):
    """264봉 미만(라벨 불가)이면 board sub-state 는 None 이지만 함수는 여전히 폴백 dict 를 반환한다
    (봉 수가 부족한 것과 캐시 자체가 없는 것[None 반환]은 다른 경우)."""
    _write_index_cache(tmp_path, "KOSPI", n=100)
    result = refresh_market_context_cache_fallback(tmp_path)
    assert result is not None
    assert result["kospi"]["trend_state"] is None  # honest — 라벨 불가
    assert result["kospi_bar_count"] == 100


def test_refresh_market_context_cache_fallback_partial_board(tmp_path):
    """한쪽 board 캐시만 있으면 그 board 만 채워지고 다른 board 는 honest None(2단계 board 독립 설계)."""
    _write_index_cache(tmp_path, "KOSPI", n=270)
    result = refresh_market_context_cache_fallback(tmp_path)
    assert result["kospi"]["trend_state"] == "bull"
    assert result["kosdaq"]["trend_state"] is None
    assert result["kosdaq_bar_count"] == 0


def test_refresh_market_context_cache_fallback_skips_recompute_when_unchanged(tmp_path):
    """fingerprint(최신 봉 날짜+봉수)가 안 바뀌면 재계산·재기록을 skip(interpretation_brief 동형)."""
    _write_index_cache(tmp_path, "KOSPI", n=270)
    first = refresh_market_context_cache_fallback(tmp_path)
    second = refresh_market_context_cache_fallback(tmp_path)
    assert first["computed_at_utc"] == second["computed_at_utc"]  # 재계산 안 됨(같은 시각 유지)
    assert first["source_fingerprint"] == second["source_fingerprint"]


def test_refresh_market_context_cache_fallback_never_raises(tmp_path, monkeypatch):
    """데몬 fail-soft 계약: 지수 캐시 파일이 손상돼도 raise 하지 않는다(구 폴백 유지 또는 None)."""
    bad = index_history_cache_path("KOSPI", tmp_path)
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text("corrupt{{{", encoding="utf-8")
    result = refresh_market_context_cache_fallback(tmp_path)  # raise 없이 반환
    assert result is None
