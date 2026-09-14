"""W6-e — market_context 의 breadth 축 배선(널 축 채우기·강등 방지·정직 사유) TDD.

실측 결함(2026-09-05 `data/state/market_context_fallback.json`): ``breadth_state``·
``advance_decline_ratio``·``above_ma200_pct``·``concentration_hhi``·``index_up_breadth_down``·
``kr_flow_state``·``foreign_net_z20``·``vkospi`` 가 전부 null 이고 confidence 가 2/7 였다.
계산 재료는 디스크에 있었는데 폴백이 ``build_market_context(None, ...)`` 로 breadth 를 통째로
버리고 있었다. 여기서 검증하는 것:

①내부지표가 들어오면 계약 필드 3축(above_ma200_pct·concentration_hhi·index_up_breadth_down)이 찬다
②``index_up_breadth_down`` 은 **같은 세션끼리만** 비교한다(지수 캐시가 하루 앞서 있을 때 두 세션을
  한 플래그로 합치지 않는다)
③폴백에 provider 가 없으면 "수급을 조회하지 않았다"는 사유가 남는다(조용한 폴백 금지)
④VKOSPI 는 소스 부재를 UNSUPPORTED 로 각인한다(대용 추정 금지)
⑤같은 세션에서 **더 빈** 재계산이 기존 파일을 덮지 않는다(두 writer 경합의 강등 방지)
⑥내부지표 일 원장은 세션 키를 덮지 않는다(측정 전제 보존)
"""
from __future__ import annotations

import json

from stockbot.market_data.breadth_internals import (
    BreadthInternalsParams,
    compute_breadth_internals,
)
from stockbot.markets.kr.market_context.market_context_builder import (
    NO_BOARD_PROVIDER_FLOW_REASON,
    VKOSPI_UNSUPPORTED_REASON,
    _filled_axis_count,
    build_market_context,
    record_market_internals_history,
    refresh_market_context_cache_fallback,
)
from stockbot.markets.kr.sources.krx_breadth_provider import (
    BREADTH_CACHE_SOURCE,
    BreadthSourceProvenance,
    CachedBreadthBuild,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import (
    index_history_cache_path,
    market_context_fallback_path,
    market_internals_history_path,
)

SESSIONS = [f"202606{d:02d}" for d in range(1, 16)]
SMALL = BreadthInternalsParams(
    ma_windows=(5,), high_low_window=5, ad_smoothing_sessions=3, min_members=3
)


def _bars(closes, *, sessions=None):
    axis = sessions or SESSIONS
    return [
        DailyBar(date=d, open=c - 0.2, high=c + 1.0, low=c - 1.0, close=c, volume=100.0)
        for d, c in zip(axis[-len(closes):], closes, strict=True)
    ]


def _internals(n_up: int, n_down: int, sessions=None):
    axis = sessions or SESSIONS
    panel = {}
    for i in range(n_up + n_down):
        rising = i < n_up
        panel[f"{i:06d}"] = _bars(
            [100.0 + (j if rising else -j) for j in range(len(axis))], sessions=axis
        )
    snap = compute_breadth_internals(panel, axis, params=SMALL)
    assert snap is not None
    return snap


def _index(closes, sessions=None):
    return _bars(closes, sessions=sessions)


def test_internals_fill_contract_only_fields():
    snap = _internals(8, 2)
    mc = build_market_context(
        None,
        asof_session="2026-06-15",
        computed_at_utc="2026-06-15T00:00:00+00:00",
        kospi_index_bars=_index([100.0 + j for j in range(len(SESSIONS))]),
        breadth_internals={"KOSPI": snap},
        concentration_hhi={"KOSPI": 0.0123},
    )
    board = mc.kospi
    assert board.above_ma200_pct is None  # 창이 짧아 200일 축은 없다 — 0 강등 아님
    assert board.concentration_hhi == 0.0123
    # 지수 상승 + A/D 8:2(>1) → 괴리 아님
    assert board.index_up_breadth_down is False


def test_index_up_breadth_down_requires_same_session():
    """지수 캐시가 breadth 보다 한 세션 앞서 있으면 그 앞선 봉으로 판정하지 않는다."""
    snap = _internals(2, 8)                       # A/D < 1 (종목은 내림)
    # 지수: 마지막 세션(20260616)만 크게 상승, breadth 세션(20260615)은 하락.
    axis = [*SESSIONS, "20260616"]
    closes = [100.0 - j for j in range(len(SESSIONS))] + [200.0]
    bars = _index(closes, sessions=axis)
    mc = build_market_context(
        None,
        asof_session="2026-06-16",
        computed_at_utc="2026-06-16T00:00:00+00:00",
        kospi_index_bars=bars,
        breadth_internals={"KOSPI": snap},
    )
    # 마지막 봉(20260616 +100%)을 썼다면 True 가 됐을 자리 — 같은 세션(20260615)은 하락이라 False.
    assert snap.session == "20260615"
    assert mc.kospi.index_up_breadth_down is False


def test_index_up_breadth_down_true_on_real_divergence():
    snap = _internals(2, 8)                       # 종목은 내림
    closes = [100.0 - j for j in range(len(SESSIONS) - 1)] + [500.0]  # 지수만 급등
    mc = build_market_context(
        None,
        asof_session="2026-06-15",
        computed_at_utc="2026-06-15T00:00:00+00:00",
        kospi_index_bars=_index(closes),
        breadth_internals={"KOSPI": snap},
    )
    assert mc.kospi.index_up_breadth_down is True


def test_no_internals_keeps_fields_none():
    mc = build_market_context(
        None,
        asof_session="2026-06-15",
        computed_at_utc="2026-06-15T00:00:00+00:00",
        kospi_index_bars=_index([100.0 + j for j in range(len(SESSIONS))]),
    )
    assert mc.kospi.above_ma200_pct is None
    assert mc.kospi.concentration_hhi is None
    assert mc.kospi.index_up_breadth_down is None


# ── 폴백 경로 ────────────────────────────────────────────────────────────────────────────

def _write_index_cache(tmp_path, market: str, n: int = 270) -> None:
    """``index_history_cache_path`` 형식([o,h,l,c])으로 n 거래일 상승추세 봉을 심는다."""
    import datetime

    from stockbot.markets.kr.market_context.krx_index_history import save_cache

    cache: dict[str, list[float] | None] = {}
    price = 2000.0
    for i in range(n):
        open_, close = price, price + 2.0
        date = (datetime.date(2024, 1, 1) + datetime.timedelta(days=i)).strftime("%Y%m%d")
        cache[date] = [open_, max(open_, close) * 1.008, min(open_, close) * 0.992, close]
        price = close
    save_cache(index_history_cache_path(market, tmp_path), cache, idx_name=market)


def test_fallback_without_provider_records_flow_reason_and_vkospi(tmp_path):
    _write_index_cache(tmp_path, "KOSPI")
    _write_index_cache(tmp_path, "KOSDAQ")
    mc = refresh_market_context_cache_fallback(tmp_path)
    assert mc is not None
    reasons = mc.get("board_context_blank_reasons") or {}
    assert reasons.get("KOSPI_flow") == NO_BOARD_PROVIDER_FLOW_REASON
    assert reasons.get("KOSDAQ_flow") == NO_BOARD_PROVIDER_FLOW_REASON
    assert (mc.get("unsupported_axes") or {}).get("vkospi") == VKOSPI_UNSUPPORTED_REASON


def test_fallback_does_not_downgrade_a_richer_same_session_file(tmp_path):
    _write_index_cache(tmp_path, "KOSPI")
    _write_index_cache(tmp_path, "KOSDAQ")
    first = refresh_market_context_cache_fallback(tmp_path)
    assert first is not None
    # 같은 세션·더 채워진 파일(수급 축 포함)을 디스크에 심어 둔다.
    richer = json.loads(json.dumps(first))
    richer["kospi"]["kr_flow_state"] = "foreign_accum"
    richer["kospi"]["foreign_net_z20"] = 1.5
    richer["source_fingerprint"] = "other-writer"
    path = market_context_fallback_path(tmp_path)
    path.write_text(json.dumps(richer), encoding="utf-8")

    again = refresh_market_context_cache_fallback(tmp_path)
    assert again["kospi"]["kr_flow_state"] == "foreign_accum"
    assert _filled_axis_count(again) > _filled_axis_count(first)
    on_disk = json.loads(path.read_text(encoding="utf-8"))
    assert on_disk["kospi"]["kr_flow_state"] == "foreign_accum"


def _build(session: str = "20260615") -> CachedBreadthBuild:
    return CachedBreadthBuild(
        requested_anchor=session,
        effective_anchor=session,
        window_sessions=len(SESSIONS),
        snapshot=None,
        internals={"KOSPI": _internals(8, 2)},
        concentration_hhi={"KOSPI": 0.0123},
        provenance=BreadthSourceProvenance(
            sources=(BREADTH_CACHE_SOURCE,), asof=session, stale=False
        ),
        symbols_scanned=10,
        symbols_with_anchor_bar=10,
    )


def test_internals_history_is_append_only_per_session(tmp_path):
    record_market_internals_history(tmp_path, _build())
    path = market_internals_history_path(tmp_path)
    first = json.loads(path.read_text(encoding="utf-8"))
    assert list(first["sessions"]) == ["2026-06-15"]
    assert first["sessions"]["2026-06-15"]["KOSPI_concentration_hhi"] == 0.0123

    # 같은 세션을 다른 값으로 다시 기록해도 원본이 보존돼야 한다(측정 전제).
    mutated = _build()
    object.__setattr__(mutated, "concentration_hhi", {"KOSPI": 0.9})
    record_market_internals_history(tmp_path, mutated)
    second = json.loads(path.read_text(encoding="utf-8"))
    assert second["sessions"]["2026-06-15"]["KOSPI_concentration_hhi"] == 0.0123


def test_internals_history_skips_operational_counters(tmp_path):
    """window_sessions/symbols_seen 같은 커버리지 카운터는 예측 후보가 아니라 원장에 안 들어간다."""
    record_market_internals_history(tmp_path, _build())
    row = json.loads(market_internals_history_path(tmp_path).read_text(encoding="utf-8"))
    keys = set(row["sessions"]["2026-06-15"])
    assert not any(k.endswith(("_window_sessions", "_symbols_seen", "_member_count")) for k in keys)
    assert "KOSPI_above_ma5_pct" not in keys  # 화이트리스트 밖 창은 원장 축이 아니다
    assert "KOSPI_advance_decline_ratio" in keys
