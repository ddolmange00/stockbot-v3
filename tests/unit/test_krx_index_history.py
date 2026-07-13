"""KRX 지수 history 백필 → regime state (I4). 순수 로직·fetch 주입(무네트워크)."""
from __future__ import annotations

from trade.observe.market_context.krx_index_history import (
    cache_to_bars,
    calendar_dates,
    index_bar_to_ohlc,
    pick_index_close,
    refresh_cache,
    regime_state_from_cache,
)
from trade.observe.providers.krx_openapi_client import KrxIndexBar


def _ib(name, o, h, low_, c):
    return KrxIndexBar(idx_name=name, date="20260710", open=o, high=h, low=low_, close=c,
                       change_pct=None, value_krw=None)


def test_index_bar_to_ohlc_valid_and_invalid():
    assert index_bar_to_ohlc(_ib("코스피", 100, 110, 95, 105)) == [100, 110, 95, 105]
    assert index_bar_to_ohlc(_ib("코스피", None, 110, 95, 105)) is None      # 빈 close
    assert index_bar_to_ohlc(_ib("코스피", 100, 90, 95, 105)) is None        # high<low
    assert index_bar_to_ohlc(_ib("코스피", 100, 110, 95, 120)) is None       # close>high


def test_pick_index_close_targets_name():
    bars = [_ib("코스피 (외국주포함)", None, None, None, None), _ib("코스피", 100, 110, 95, 105)]
    assert pick_index_close(bars, "코스피") == [100, 110, 95, 105]
    assert pick_index_close(bars, "코스닥") is None   # 부재


def test_calendar_dates():
    ds = calendar_dates("20260710", 3)
    assert ds == ["20260707", "20260708", "20260709", "20260710"]   # 오래된→최신


def test_refresh_cache_incremental_and_marks_non_trading():
    calls = []

    def _fetch(d):
        calls.append(d)
        return [100.0, 110.0, 95.0, 105.0] if d != "20260711" else None  # 11=비거래일

    cache: dict = {"20260709": [1, 2, 0.5, 1.5]}   # 이미 캐시됨
    refresh_cache(_fetch, ["20260709", "20260710", "20260711"], cache)
    assert calls == ["20260710", "20260711"]        # 캐시된 09 는 재fetch 안 함(증분)
    assert cache["20260711"] is None                # 비거래일 마커(재fetch 방지)
    # 두 번째 호출 = 아무것도 재fetch 안 함
    calls.clear()
    refresh_cache(_fetch, ["20260710", "20260711"], cache)
    assert calls == []


def test_cache_to_bars_chronological_skips_none():
    cache = {"20260710": [1, 2, 0.5, 1.5], "20260709": None, "20260708": [10, 12, 9, 11]}
    bars = cache_to_bars(cache)
    assert [b.date for b in bars] == ["20260708", "20260710"]   # None 스킵·오름차순
    assert bars[0].close == 11 and bars[0].volume == 0.0


def test_regime_state_none_below_264():
    cache = {f"2026{i:04d}": [100, 101, 99, 100] for i in range(1, 100)}  # <264
    assert regime_state_from_cache(cache) is None


def test_regime_state_activates_on_264_uptrend():
    # 300봉 강한 상승추세 → regime LABEL 활성(None 아님·classify_kospi_state 산출).
    from datetime import date, timedelta
    start = date(2025, 1, 1)
    cache = {}
    for i in range(300):
        d = (start + timedelta(days=i)).strftime("%Y%m%d")
        base = 1000.0 + i * 5.0     # 단조 상승
        cache[d] = [base, base + 4, base - 2, base + 3]
    state = regime_state_from_cache(cache)
    assert state is not None and state in {"bull", "sideways", "bear"}  # inert 해소(264봉 충족)


def test_cache_disk_round_trip_preserves_none(tmp_path):
    from trade.observe.market_context.krx_index_history import load_cache, save_cache
    cache = {"20260708": [10.0, 12.0, 9.0, 11.0], "20260709": None, "20260710": [11.0, 13.0, 10.0, 12.0]}
    p = tmp_path / "kospi_index_history.json"
    save_cache(p, cache, idx_name="코스피")
    back = load_cache(p)
    assert back == cache                      # None(비거래일 마커) 보존
    assert load_cache(tmp_path / "missing.json") == {}   # 부재 → {}


def test_load_cache_drops_corrupt_rows(tmp_path):
    from trade.observe.market_context.krx_index_history import load_cache
    from trade.shared.utils.atomic_json import write_json
    p = tmp_path / "c.json"
    write_json(p, {"version": 1, "idx_name": "코스피",
                   "bars": {"20260708": [1, 2, 0.5, 1.5], "20260709": [1, 2], "bad": "x"}})
    got = load_cache(p)
    assert "20260708" in got and "20260709" not in got and "bad" not in got  # 손상 omit(재fetch)


def test_build_index_fetch_one_injected():
    from trade.observe.market_context.krx_index_history import build_index_fetch_one
    payload = {"OutBlock_1": [
        {"IDX_NM": "코스피", "BAS_DD": "20260710", "CLSPRC_IDX": "7475.94",
         "OPNPRC_IDX": "7400", "HGPRC_IDX": "7500", "LWPRC_IDX": "7380", "FLUC_RT": "1.0"}]}
    fetch_one = build_index_fetch_one(lambda u, p, h: payload, "KEY", market="KOSPI")
    assert fetch_one("20260710") == [7400.0, 7500.0, 7380.0, 7475.94]


def test_build_index_fetch_one_failsoft():
    from trade.observe.market_context.krx_index_history import build_index_fetch_one
    def _boom(u, p, h):
        raise RuntimeError("network")
    fetch_one = build_index_fetch_one(_boom, "KEY")
    assert fetch_one("20260710") is None   # 예외 → honest-None(regime 안전)


def test_build_regime_bar_source_caches_and_incremental(tmp_path):
    from trade.observe.market_context.krx_index_history import build_regime_bar_source
    cp = tmp_path / "kospi_hist.json"
    fetched = []

    def gj(url, params, headers):
        d = params["basDd"]
        fetched.append(d)
        # 20260709 만 거래일(코스피 행)·나머지 비거래일(빈 OutBlock). 20260710=오늘(td)은 fetch 자체 안 됨.
        if d == "20260709":
            return {"OutBlock_1": [{"IDX_NM": "코스피", "BAS_DD": d, "CLSPRC_IDX": "7475.94",
                    "OPNPRC_IDX": "7400", "HGPRC_IDX": "7500", "LWPRC_IDX": "7380", "FLUC_RT": "1"}]}
        return {"OutBlock_1": []}

    src = build_regime_bar_source(gj, "KEY", cache_path=cp, lookback_cal_days=3)
    bars = src("20260710")   # 콜드: 완료봉(07-07~09)만 fetch·오늘(10) 제외
    assert len(bars) == 1 and bars[0].date == "20260709" and bars[0].close == 7475.94
    assert cp.exists()                          # 디스크 캐시 영속
    assert "20260710" not in fetched            # ★S2: 오늘(미settle)은 fetch/캐시 금지(오염 방지)
    assert len(fetched) == 3                     # 완료 세션 3(07-07/08/09)만

    # 웜 캐시 재호출(같은 날) = 재fetch 0(완료봉 전부 캐시됨·비거래일 마커 포함)
    fetched.clear()
    src("20260710")
    assert fetched == []                        # 증분: 비블로킹


def test_build_krx_regime_bar_source_gates_on_key(tmp_path):
    from trade.observe.orchestration.live_providers import build_krx_regime_bar_source

    class _S:
        def __init__(self, v): self._v = v
        def get(self, k, default=""): return self._v if k == "KRX_OPENAPI_KEY" else default

    assert build_krx_regime_bar_source(_S(""), cache_path=tmp_path / "c.json") is None   # 키 부재→None(fail-soft)
    src = build_krx_regime_bar_source(_S("KEY"), cache_path=tmp_path / "c.json")
    assert callable(src)   # 키 있으면 bar_source 반환


def test_refresh_cache_max_fetch_caps_newest_first():
    calls = []

    def _fetch(d):
        calls.append(d)
        return [1.0, 2.0, 0.5, 1.5]

    cache: dict = {}
    # dates 오래된→최신 10개·max_fetch=3 → 최신 3만 fetch(오늘봉 포함)
    dates = [f"202607{d:02d}" for d in range(1, 11)]
    refresh_cache(_fetch, dates, cache, max_fetch=3)
    assert calls == ["20260708", "20260709", "20260710"]   # 최신 3(=trailing·오늘봉 확보)
    assert set(cache) == {"20260708", "20260709", "20260710"}


def test_index_history_cache_path_market_namespaced(tmp_path):
    from trade.shared.paths import index_history_cache_path
    assert index_history_cache_path("KOSPI").name == "kospi_index_history.json"
    assert index_history_cache_path("KOSDAQ").name == "kosdaq_index_history.json"
    assert index_history_cache_path("KOSPI", tmp_path).parent == tmp_path   # state_dir 격리


def test_build_krx_regime_feeds_gates_on_key():
    from trade.observe.orchestration.live_providers import build_krx_regime_feeds

    class _S:
        def __init__(self, v): self._v = v
        def get(self, k, default=""): return self._v if k == "KRX_OPENAPI_KEY" else default

    # 키 부재 → (None, None) = KIS 폴백(회귀0)
    assert build_krx_regime_feeds(_S("")) == (None, None)
    # 키 있으면 KOSPI feed 반환(KOSDAQ 도 KRX 지수라 별 소스)
    kospi, kosdaq = build_krx_regime_feeds(_S("KEY"))
    assert kospi is not None and hasattr(kospi, "get_regime")
    assert kosdaq is not None and hasattr(kosdaq, "get_regime")


def test_bar_source_never_caches_today_even_if_partial(tmp_path):
    """★S2 회귀: 오늘(td)이 partial/값을 줘도 캐시 안 함(settled 오인=MA 왜곡·영구고착 방지)."""
    from trade.observe.market_context.krx_index_history import build_regime_bar_source, load_cache

    def gj(url, params, headers):
        d = params["basDd"]
        return {"OutBlock_1": [{"IDX_NM": "코스피", "BAS_DD": d, "CLSPRC_IDX": "999",
                "OPNPRC_IDX": "999", "HGPRC_IDX": "1000", "LWPRC_IDX": "998"}]}

    cp = tmp_path / "c.json"
    src = build_regime_bar_source(gj, "KEY", cache_path=cp, lookback_cal_days=2)
    src("20260710")
    cache = load_cache(cp)
    assert "20260710" not in cache             # 오늘 미캐시(partial 오염 원천차단)
    assert cache and all(d < "20260710" for d in cache)  # 완료 세션(<td)만
