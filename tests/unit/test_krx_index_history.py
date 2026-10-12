"""KRX 지수 history 백필 → regime state (I4). 순수 로직·fetch 주입(무네트워크)."""
from __future__ import annotations

from stockbot.markets.kr.market_context.krx_index_history import (
    FetchFailed,
    cache_to_bars,
    calendar_dates,
    index_bar_to_ohlc,
    pick_index_close,
    refresh_cache,
    regime_state_from_cache,
)
from stockbot.markets.kr.sources.krx_openapi_client import KrxIndexBar


def _ib(name, o, h, low_, c):
    return KrxIndexBar(idx_name=name, date="20260710", open=o, high=h, low=low_, close=c,
                       change_pct=None, value_krw=None)


def test_index_bar_to_ohlc_valid_and_invalid():
    assert index_bar_to_ohlc(_ib("코스피", 100, 110, 95, 105)) == [100, 110, 95, 105]
    assert index_bar_to_ohlc(_ib("코스피", None, 110, 95, 105)) is None      # 빈 close
    assert index_bar_to_ohlc(_ib("코스피", 100, 90, 95, 105)) is None        # high<low
    assert index_bar_to_ohlc(_ib("코스피", 100, 110, 95, 120)) is None       # close>high
    assert index_bar_to_ohlc(_ib("코스피", 120, 110, 95, 105)) is None       # open>high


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
    from stockbot.markets.kr.market_context.krx_index_history import load_cache, save_cache
    cache = {"20260708": [10.0, 12.0, 9.0, 11.0], "20260709": None, "20260710": [11.0, 13.0, 10.0, 12.0]}
    p = tmp_path / "kospi_index_history.json"
    save_cache(p, cache, idx_name="코스피")
    back = load_cache(p)
    assert back == cache                      # None(비거래일 마커) 보존
    assert load_cache(tmp_path / "missing.json") == {}   # 부재 → {}


def test_failures_roundtrip_and_backward_compat_without_failures_key(tmp_path):
    """요구사항5 인접: failures envelope 은 additive-only — 구 포맷(키 없음) 로드는 여전히 {}."""
    from stockbot.markets.kr.market_context.krx_index_history import (
        load_cache,
        load_failures,
        save_cache,
    )
    p = tmp_path / "c.json"
    save_cache(p, {"20260710": None}, idx_name="코스피", failures={"20260709": "exception:RuntimeError"})
    assert load_failures(p) == {"20260709": "exception:RuntimeError"}
    assert load_cache(p) == {"20260710": None}   # bars 로드는 failures 유무와 무관

    p2 = tmp_path / "c2.json"   # failures 미제공(구 408봉 파일과 동형) → {}
    save_cache(p2, {"20260710": None}, idx_name="코스피")
    assert load_failures(p2) == {}
    assert load_cache(p2) == {"20260710": None}


def test_load_cache_drops_corrupt_rows(tmp_path):
    from stockbot.markets.kr.market_context.krx_index_history import load_cache
    from stockbot.shared.utils.atomic_json import write_json
    p = tmp_path / "c.json"
    write_json(p, {"version": 1, "idx_name": "코스피",
                   "bars": {"20260708": [1, 2, 0.5, 1.5], "20260709": [1, 2], "bad": "x"}})
    got = load_cache(p)
    assert "20260708" in got and "20260709" not in got and "bad" not in got  # 손상 omit(재fetch)


def test_load_cache_drops_impossible_range_so_refresh_can_refetch(tmp_path):
    from stockbot.markets.kr.market_context.krx_index_history import load_cache
    from stockbot.shared.utils.atomic_json import write_json
    p = tmp_path / "c.json"
    write_json(p, {
        "version": 1,
        "idx_name": "코스피",
        "bars": {"20260710": [120, 110, 95, 105]},
    })
    assert load_cache(p) == {}


def test_build_index_fetch_one_injected():
    from stockbot.markets.kr.market_context.krx_index_history import build_index_fetch_one
    payload = {"OutBlock_1": [
        {"IDX_NM": "코스피", "BAS_DD": "20260710", "CLSPRC_IDX": "7475.94",
         "OPNPRC_IDX": "7400", "HGPRC_IDX": "7500", "LWPRC_IDX": "7380", "FLUC_RT": "1.0"}]}
    fetch_one = build_index_fetch_one(lambda u, p, h: payload, "KEY", market="KOSPI")
    assert fetch_one("20260710") == [7400.0, 7500.0, 7380.0, 7475.94]


def test_build_index_fetch_one_failsoft():
    """예외 → FetchFailed(SH-8.5) — 더 이상 honest-None 이 아니다(캐시 안 씀·재시도 대상)."""
    from stockbot.markets.kr.market_context.krx_index_history import build_index_fetch_one
    def _boom(u, p, h):
        raise RuntimeError("network")
    fetch_one = build_index_fetch_one(_boom, "KEY")
    result = fetch_one("20260710")
    assert isinstance(result, FetchFailed) and result.reason == "exception:RuntimeError"


def test_build_index_fetch_one_empty_response_is_failure_not_absence():
    """빈 응답(행 0개) → FetchFailed(SH-8.5 §설계1 — SH-5.3 과 같은 '빈 성공=succeeded' 반복 방지)."""
    from stockbot.markets.kr.market_context.krx_index_history import build_index_fetch_one
    fetch_one = build_index_fetch_one(lambda u, p, h: {"OutBlock_1": []}, "KEY")
    result = fetch_one("20260710")
    assert isinstance(result, FetchFailed) and result.reason == "empty_response"


def test_build_index_fetch_one_target_absent_in_nonempty_response_is_legit_none():
    """정상 응답(비어있지 않음)인데 대상 지수 행만 없음 → None(확인된 비거래일 — 실패와 구분)."""
    from stockbot.markets.kr.market_context.krx_index_history import build_index_fetch_one
    payload = {"OutBlock_1": [{"IDX_NM": "코스피 200", "BAS_DD": "20260710", "CLSPRC_IDX": "",
               "OPNPRC_IDX": "", "HGPRC_IDX": "", "LWPRC_IDX": "", "FLUC_RT": ""}]}
    fetch_one = build_index_fetch_one(lambda u, p, h: payload, "KEY", idx_name="코스피")
    assert fetch_one("20260710") is None


def test_refresh_cache_failure_not_cached_and_retried_next_call():
    """요구사항1·2: 실패(예외/빈응답)는 캐시에 안 들어가고 다음 refresh_cache 호출에서 자동 재시도된다."""
    attempts = {"n": 0}

    def _fetch(d):
        attempts["n"] += 1
        return FetchFailed(reason="exception:RuntimeError") if attempts["n"] == 1 else [1.0, 2.0, 0.5, 1.5]

    cache: dict = {}
    failures: dict = {}
    refresh_cache(_fetch, ["20260710"], cache, failures=failures)
    assert cache == {}                              # 실패 → 캐시 안 됨
    assert failures == {"20260710": "exception:RuntimeError"}
    refresh_cache(_fetch, ["20260710"], cache)       # 재호출 = 여전히 미캐시라 자동 재시도
    assert cache["20260710"] == [1.0, 2.0, 0.5, 1.5]
    assert attempts["n"] == 2


def test_refresh_cache_legit_absence_outside_window_not_retried():
    """요구사항3: 정상 응답인데 대상지수 부재(None) → 캐시되고, 오래된 날짜(창 밖)는 재시도 안 됨."""
    calls = []

    def _fetch(d):
        calls.append(d)
        return None  # 정상 응답·대상지수 부재(legit absence)

    dates = [f"202601{d:02d}" for d in range(1, 21)]  # 20개(오래된→최신)
    cache = {dates[0]: None}   # 가장 오래된 날짜만 이미 확인된 비거래일로 캐시됨
    refresh_cache(_fetch, dates, cache, retry_window_days=5)   # 최근 5일만 강제재시도 대상
    assert dates[0] not in calls   # 창 밖(오래된 날짜) = 재시도 안 됨


def test_refresh_cache_recent_none_within_window_is_retried():
    """요구사항4: 최근 N 거래일 안의 기존 None 은 원인 불문 재시도 대상에 포함된다(고착 None 자동복구)."""
    calls = []

    def _fetch(d):
        calls.append(d)
        return [9.0, 9.0, 9.0, 9.0]

    dates = [f"202601{d:02d}" for d in range(1, 21)]
    recent_date = dates[-3]                 # 최근 5일 창 안
    cache = {recent_date: None}             # 구버전 버그로 고착됐을 수 있는 None
    refresh_cache(_fetch, dates, cache, retry_window_days=5)
    assert recent_date in calls             # 창 안 → 강제 재시도됨
    assert cache[recent_date] == [9.0, 9.0, 9.0, 9.0]   # 재시도 성공 → 갱신


def test_build_regime_bar_source_caches_and_incremental(tmp_path):
    """순수 증분 캐싱(retry_window=0 로 격리 — 창 재시도는 별도 테스트 소관)."""
    from stockbot.markets.kr.market_context.krx_index_history import build_regime_bar_source
    cp = tmp_path / "kospi_hist.json"
    fetched = []

    def gj(url, params, headers):
        d = params["basDd"]
        fetched.append(d)
        # 20260709 만 거래일(코스피 행)·나머지는 정상 응답이지만 대상지수(코스피) 행이 없음(legit absence).
        # 20260710=오늘(td)은 fetch 자체 안 됨.
        if d == "20260709":
            return {"OutBlock_1": [{"IDX_NM": "코스피", "BAS_DD": d, "CLSPRC_IDX": "7475.94",
                    "OPNPRC_IDX": "7400", "HGPRC_IDX": "7500", "LWPRC_IDX": "7380", "FLUC_RT": "1"}]}
        return {"OutBlock_1": [{"IDX_NM": "코스피 200", "BAS_DD": d, "CLSPRC_IDX": "",
                "OPNPRC_IDX": "", "HGPRC_IDX": "", "LWPRC_IDX": "", "FLUC_RT": ""}]}

    src = build_regime_bar_source(gj, "KEY", cache_path=cp, lookback_cal_days=3, retry_window_trading_days=0)
    bars = src("20260710")   # 콜드: 완료봉(07-07~09)만 fetch·오늘(10) 제외
    assert len(bars) == 1 and bars[0].date == "20260709" and bars[0].close == 7475.94
    assert cp.exists()                          # 디스크 캐시 영속
    assert "20260710" not in fetched            # ★S2: 오늘(미settle)은 fetch/캐시 금지(오염 방지)
    assert len(fetched) == 3                     # 완료 세션 3(07-07/08/09)만

    # 웜 캐시 재호출(같은 날) = 재fetch 0(완료봉 전부 캐시됨·비거래일 마커 포함, retry_window=0 이라 재확인 안 함)
    fetched.clear()
    src("20260710")
    assert fetched == []                        # 증분: 비블로킹


def test_build_regime_bar_source_auto_heals_stuck_none_within_retry_window(tmp_path):
    """SH-8.5 핵심 회귀: 창 안의 기존 None(구버전에서 고착됐을 수 있음)이 자동 재시도되어 복구되고,
    복구된 날짜의 실패 사유는 failures envelope 에서 제거된다."""
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_regime_bar_source,
        load_cache,
        load_failures,
        save_cache,
    )
    cp = tmp_path / "kospi_hist.json"
    # 사전상태: 20260708 이 None 으로 고착(원인 불문) + 20260709 는 이미 정상 캐시.
    save_cache(cp, {"20260708": None, "20260709": [1.0, 1.0, 1.0, 1.0]}, idx_name="코스피")

    def gj(url, params, headers):
        d = params["basDd"]
        if d == "20260708":
            return {"OutBlock_1": [{"IDX_NM": "코스피", "BAS_DD": d, "CLSPRC_IDX": "50",
                    "OPNPRC_IDX": "49", "HGPRC_IDX": "51", "LWPRC_IDX": "48", "FLUC_RT": "0"}]}
        return {"OutBlock_1": []}   # 나머지(오늘 이전 미포함 범위)는 실패

    src = build_regime_bar_source(
        gj, "KEY", cache_path=cp, lookback_cal_days=3, retry_window_trading_days=10,
    )
    src("20260710")
    cache = load_cache(cp)
    assert cache["20260708"] == [49.0, 51.0, 48.0, 50.0]   # 고착 None 자동 복구
    failures = load_failures(cp)
    assert "20260708" not in failures                       # 복구된 날짜는 실패기록 제거


def test_build_krx_regime_bar_source_gates_on_key(tmp_path):
    from stockbot.markets.kr.sources.desk_collectors import build_krx_regime_bar_source

    class _S:
        def __init__(self, v): self._v = v
        def get(self, k, default=""): return self._v if k == "KRX_OPENAPI_KEY" else default
        def get_int(self, k, default): return default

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
    from stockbot.shared.paths import index_history_cache_path
    assert index_history_cache_path("KOSPI").name == "kospi_index_history.json"
    assert index_history_cache_path("KOSDAQ").name == "kosdaq_index_history.json"
    assert index_history_cache_path("KOSPI", tmp_path).parent == tmp_path   # state_dir 격리


def test_bar_source_never_caches_today_even_if_partial(tmp_path):
    """★S2 회귀: 오늘(td)이 partial/값을 줘도 캐시 안 함(settled 오인=MA 왜곡·영구고착 방지)."""
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_regime_bar_source,
        load_cache,
    )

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


# ---------------------------------------------------------------------------
# SH-8.11(owner 2026-07-22): KIS 1차 · KRX 폴백
# ---------------------------------------------------------------------------

class _FakeTrIds:
    index_chart = "FHKUP03500100"


class _FakeConfig:
    tr_ids = _FakeTrIds()


class _FakeKisClient:
    """client.query(tr_id=, path=, params=) 호출을 기록하는 최소 mock(계좌 필드 없음 — quote-only)."""

    def __init__(self, respond):
        self.config = _FakeConfig()
        self.calls: list[dict] = []
        self._respond = respond  # (params) -> payload dict | raises

    def query(self, *, tr_id, path, params):
        self.calls.append(dict(params))
        return self._respond(params)


def _kis_row(date: str, close: float) -> dict:
    return {
        "stck_bsop_date": date, "bstp_nmix_oprc": str(close - 1), "bstp_nmix_hgpr": str(close + 1),
        "bstp_nmix_lwpr": str(close - 2), "bstp_nmix_prpr": str(close), "acml_vol": "1000",
    }


def test_build_kis_index_fetch_one_memoizes_range_in_one_call():
    """264+ 거래일 백필도 [date,date+chunk] 1콜로 여러 날짜를 메모이즈 — 콜 수가 날짜 수보다 훨씬 적다."""
    from stockbot.markets.kr.market_context.krx_index_history import build_kis_index_fetch_one

    def respond(params):
        assert params["FID_INPUT_ISCD"] == "1001"   # 코스닥
        return {"output2": [_kis_row("20260709", 750.0), _kis_row("20260708", 745.0)]}

    client = _FakeKisClient(respond)
    fetch_one = build_kis_index_fetch_one(client, market="KOSDAQ", max_date="20260709")

    # refresh_cache 는 오래된→최신 순회한다 — 가장 오래된 날짜부터 호출해야 창이 전 구간을 덮는다.
    assert fetch_one("20260701") is None                           # 첫 호출이 [01,09] 창 1콜 트리거·비거래일
    assert fetch_one("20260708") == [744.0, 746.0, 743.0, 745.0]   # 같은 창 안·재콜 없이 즉시 반환
    assert fetch_one("20260709") == [749.0, 751.0, 748.0, 750.0]   # 같은 창 안·재콜 없이 즉시 반환
    assert len(client.calls) == 1                                  # 여러 날짜 = 1콜


def test_build_kis_index_fetch_one_never_exceeds_max_date():
    """SH-8.5 고착 None 재발 방지: 창이 max_date(=호출자 lookback 의 실제 최신 필요일)를 못 넘는다."""
    from stockbot.markets.kr.market_context.krx_index_history import build_kis_index_fetch_one

    def respond(params):
        # FID_INPUT_DATE_2 가 미래(max_date 초과)로 새면 이 assert 가 실패한다.
        assert params["FID_INPUT_DATE_2"] == "20260705"
        return {"output2": []}

    client = _FakeKisClient(respond)
    # range_chunk_cal_days 기본(45)이면 20260701+45일 = 미래 → max_date=20260705 로 반드시 캡핑.
    fetch_one = build_kis_index_fetch_one(client, market="KOSPI", max_date="20260705")
    result = fetch_one("20260701")
    assert isinstance(result, FetchFailed) and result.reason == "empty_response"
    assert len(client.calls) == 1


def test_empty_kis_range_allows_krx_fallback():
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_kis_index_fetch_one,
        build_kis_then_krx_fetch_one,
    )

    client = _FakeKisClient(lambda _params: {"output2": []})
    kis = build_kis_index_fetch_one(client, market="KOSPI", max_date="20260705")
    krx_calls = []

    def krx(date):
        krx_calls.append(date)
        return [100.0, 101.0, 99.0, 100.5]

    combined = build_kis_then_krx_fetch_one(kis, krx)
    assert combined("20260701") == [100.0, 101.0, 99.0, 100.5]
    assert krx_calls == ["20260701"]


def test_build_kis_then_krx_fetch_one_falls_back_only_on_kis_failure():
    from stockbot.markets.kr.market_context.krx_index_history import (
        FetchFailed,
        build_kis_then_krx_fetch_one,
    )

    krx_calls = []

    def krx_fetch_one(d):
        krx_calls.append(d)
        return [1.0, 2.0, 0.5, 1.5]

    def kis_fetch_one(d):
        return FetchFailed(reason="boom") if d == "20260708" else [9.0, 9.5, 8.5, 9.2]

    provenance: dict = {}
    fetch_one = build_kis_then_krx_fetch_one(kis_fetch_one, krx_fetch_one, provenance=provenance)

    assert fetch_one("20260707") == [9.0, 9.5, 8.5, 9.2]   # KIS 성공 → KRX 미호출
    assert krx_calls == []
    assert fetch_one("20260708") == [1.0, 2.0, 0.5, 1.5]   # KIS 실패 → KRX 폴백
    assert krx_calls == ["20260708"]
    assert provenance == {"20260707": "kis", "20260708": "krx"}


def test_build_kis_krx_regime_bar_source_fills_gap_krx_cannot_and_records_provenance(tmp_path):
    """owner 실사고 재현: KRX 는 대상 지수 결손, KIS 는 정상 반환 → 최종 캐시가 KIS 로 채워지고
    provenance 가 그걸 증명한다."""
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_kis_krx_regime_bar_source,
        load_cache,
        load_provenance,
    )

    def krx_get_json(url, params, headers):
        return {"OutBlock_1": []}   # KRX 는 전 구간 실패(코스닥 결손 재현)

    def kis_respond(params):
        return {"output2": [_kis_row("20260708", 753.34), _kis_row("20260709", 754.0)]}

    kis_client = _FakeKisClient(kis_respond)
    cp = tmp_path / "kosdaq_hist.json"
    src = build_kis_krx_regime_bar_source(
        kis_client, krx_get_json, "KRXKEY", cache_path=cp, market="KOSDAQ", idx_name="코스닥",
        lookback_cal_days=3, retry_window_trading_days=0,
    )
    bars = src("20260710")
    assert {b.date for b in bars} == {"20260708", "20260709"}
    cache = load_cache(cp)
    assert cache["20260708"] == [752.34, 754.34, 751.34, 753.34]
    assert load_provenance(cp) == {"20260708": "kis", "20260709": "kis"}
    assert len(kis_client.calls) == 1   # 1콜로 두 날짜 확보(백필 콜 절감)


# ── 개정 창(lead 97 2026-10-12) — 15:30 커서 전환 때 받은 마감 동시호가 전 값이 굳은 사고의 수리 ──
# 실측: 캐시 KOSPI 10-08 6666.92(공식 6625.93) · 10-07 6816.00(공식 6803.90). refresh_cache 는 캐시된
# 날짜를 다시 받지 않아 스스로 고치지 못했다.

_OLD = [6900.0, 6950.0, 6880.0, 6941.39]
_SAME = [6864.25, 6977.77, 6800.0, 6803.9]
_WRONG = [6808.68, 6810.83, 6650.29, 6666.92]
_RIGHT = [6808.68, 6810.83, 6610.0, 6625.93]


def test_revise_recent_overwrites_only_differing_bars_of_the_last_trading_days():
    from stockbot.markets.kr.market_context.krx_index_history import revise_recent

    cache = {"20261002": [1.0, 2.0, 0.5, 1.5], "20261003": None, "20261006": _OLD,
             "20261007": _SAME, "20261008": _WRONG, "20261009": None}
    answers = {"20261006": _OLD, "20261007": [*_SAME[:3], _SAME[3] + 0.004], "20261008": _RIGHT}
    asked: list[str] = []

    def reference(day):
        asked.append(day)
        return answers[day], "krx"

    revised = revise_recent(reference, sorted(cache), cache, recent_bars=3)
    assert asked == ["20261006", "20261007", "20261008"]   # 봉 있는 최근 3거래일만(None·창 밖 제외)
    assert revised == {"20261008": {"from": _WRONG, "to": _RIGHT, "source": "krx"}}
    assert cache["20261008"] == _RIGHT
    assert cache["20261007"] == _SAME                       # 허용 오차(0.005) 안 = 그대로
    assert cache["20261002"] == [1.0, 2.0, 0.5, 1.5] and cache["20261009"] is None


def test_revise_recent_keeps_the_bar_when_the_reference_fails_or_says_no_bar():
    from stockbot.markets.kr.market_context.krx_index_history import revise_recent

    cache = {"20261007": _SAME, "20261008": _WRONG}
    answers = {"20261007": (None, "kis"), "20261008": (FetchFailed(reason="empty_response"), "kis")}
    assert revise_recent(lambda d: answers[d], sorted(cache), cache, recent_bars=3) == {}
    assert cache == {"20261007": _SAME, "20261008": _WRONG}   # 실패·부재 신호로 거래일 봉을 지우지 않는다

    def never(_day):
        raise AssertionError("recent_bars=0 must not fetch")

    assert revise_recent(never, sorted(cache), cache, recent_bars=0) == {}


def _krx_payload(day, ohlc):
    o, h, low, c = ohlc
    return {"OutBlock_1": [{"IDX_NM": "코스피", "BAS_DD": day, "OPNPRC_IDX": str(o), "HGPRC_IDX": str(h),
                            "LWPRC_IDX": str(low), "CLSPRC_IDX": str(c), "FLUC_RT": "0"}]}


def _kis_bar(close):
    return [close - 1, close + 1, close - 2, close]


def test_kis_krx_bar_source_revises_the_stuck_close_and_follows_krx_where_it_differs(tmp_path):
    """10-08 이 동시호가 전 값으로 굳은 캐시 → 개정 창이 KIS 재수신·KRX 와 대조해 KRX 봉으로 덮고
    provenance·revisions 에 남긴다. KRX 가 아직 안 주는 날(빈 응답)은 KIS 가 기준이다."""
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_kis_krx_regime_bar_source,
        load_cache,
        load_provenance,
        load_revisions,
        save_cache,
    )

    cp = tmp_path / "kospi_index_history.json"
    stuck = _kis_bar(6666.92)
    save_cache(cp, {"20261006": _kis_bar(6941.39), "20261007": _kis_bar(6803.9), "20261008": stuck},
               idx_name="코스피", provenance={"20261006": "kis", "20261007": "kis", "20261008": "kis"})
    krx_bar = [6624.93, 6626.93, 6623.93, 6625.9]   # KRX 공식(KIS 6625.93 과 0.03 차)

    def krx_get_json(url, params, headers):
        day = params["basDd"]
        return _krx_payload(day, krx_bar) if day == "20261008" else {"OutBlock_1": []}

    def kis_respond(params):
        return {"output2": [_kis_row("20261008", 6625.93), _kis_row("20261007", 6803.9),
                            _kis_row("20261006", 6941.39)]}

    kis_client = _FakeKisClient(kis_respond)
    src = build_kis_krx_regime_bar_source(
        kis_client, krx_get_json, "KRXKEY", cache_path=cp, lookback_cal_days=3,
        retry_window_trading_days=0, revise_recent_trading_days=3,
    )
    src("20261009")
    cache = load_cache(cp)
    assert cache["20261008"] == krx_bar
    assert cache["20261007"] == _kis_bar(6803.9)
    provenance = load_provenance(cp)
    assert provenance == {"20261006": "kis", "20261007": "kis", "20261008": "krx-revised-20261009"}
    assert load_revisions(cp) == {
        "20261008": [{"from": stuck, "to": krx_bar, "source": "krx", "stamp": "20261009"}],
    }
    assert len(kis_client.calls) == 1   # 결측 없음 → 개정 기준의 KIS 범위 1콜뿐

    # 다시 불러도 같은 값이면 쓰지 않는다(이력·출처 그대로).
    src("20261010")
    assert load_revisions(cp)["20261008"] == [{"from": stuck, "to": krx_bar, "source": "krx", "stamp": "20261009"}]
    assert load_provenance(cp)["20261008"] == "krx-revised-20261009"


def test_kis_krx_bar_source_without_the_window_keeps_the_old_behaviour(tmp_path):
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_kis_krx_regime_bar_source,
        load_cache,
        save_cache,
    )

    cp = tmp_path / "kospi_index_history.json"
    stuck = _kis_bar(6666.92)
    save_cache(cp, {"20261006": _kis_bar(6941.39), "20261007": _kis_bar(6803.9), "20261008": stuck},
               idx_name="코스피")

    def krx_get_json(url, params, headers):
        raise AssertionError("no KRX call without a missing date or a revision window")

    kis_client = _FakeKisClient(lambda params: {"output2": [_kis_row("20261008", 6625.93)]})
    src = build_kis_krx_regime_bar_source(
        kis_client, krx_get_json, "KRXKEY", cache_path=cp, lookback_cal_days=3, retry_window_trading_days=0,
    )
    src("20261009")
    assert load_cache(cp)["20261008"] == stuck
    assert kis_client.calls == []


def test_revision_runs_alongside_max_fetch_and_the_newest_missing_date_is_still_fetched(tmp_path):
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_regime_bar_source,
        load_cache,
        load_provenance,
        save_cache,
    )

    cp = tmp_path / "kospi_index_history.json"
    save_cache(cp, {"20261006": _OLD, "20261007": _WRONG}, idx_name="코스피")
    official = {"20261006": _OLD, "20261007": _RIGHT, "20261008": _SAME}
    fetched: list[str] = []

    def gj(url, params, headers):
        day = params["basDd"]
        fetched.append(day)
        return _krx_payload(day, official[day])

    src = build_regime_bar_source(
        gj, "KEY", cache_path=cp, lookback_cal_days=3, max_fetch_per_call=1,
        retry_window_trading_days=0, revise_recent_trading_days=3,
    )
    src("20261009")
    assert fetched == ["20261008", "20261006", "20261007", "20261008"]   # 결측 1건 + 개정 창 3거래일
    cache = load_cache(cp)
    assert cache["20261008"] == _SAME and cache["20261007"] == _RIGHT and cache["20261006"] == _OLD
    assert load_provenance(cp) == {"20261007": "krx-revised-20261009"}


def test_desk_wiring_turns_the_revision_window_on_by_default(monkeypatch, tmp_path):
    import stockbot.markets.kr.market_context.krx_index_history as subject
    from stockbot.markets.kr.sources.desk_collectors import build_krx_regime_bar_source
    from stockbot.shared.utils.env_loader import Settings

    seen: list[int] = []

    def _capture(*_args, **kwargs):
        seen.append(kwargs["revise_recent_trading_days"])
        return lambda _td: []

    monkeypatch.setattr(subject, "build_kis_krx_regime_bar_source", _capture)
    build_krx_regime_bar_source(Settings({"KRX_OPENAPI_KEY": "KEY"}, "test"),
                                cache_path=tmp_path / "c.json", client=object())
    build_krx_regime_bar_source(
        Settings({"KRX_OPENAPI_KEY": "KEY", "KRX_INDEX_REVISE_RECENT_TRADING_DAYS": "0"}, "test"),
        cache_path=tmp_path / "c.json", client=object(),
    )
    assert seen == [subject.REVISE_RECENT_TRADING_DAYS_DEFAULT, 0] and seen[0] == 3


# ── 유지 작업은 커서당 1회(lead 97 2026-10-12) — desk_sections 는 2분마다 새 프로세스라 메모리 게이트가
# 매번 비어, 4e98e2a4 뒤 개정 창이 실행마다 KRX 6·KIS 2 콜을 냈다. 표지는 envelope ``maintenance``.


def _settled_cache(cp):
    from stockbot.markets.kr.market_context.krx_index_history import save_cache

    save_cache(cp, {"20261003": None, "20261004": None, "20261005": None, "20261006": _kis_bar(6941.39),
                    "20261007": _kis_bar(6803.9), "20261008": _kis_bar(6625.93), "20261009": None},
               idx_name="코스피")


def test_maintenance_runs_once_per_cursor_and_records_the_calls(tmp_path):
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_kis_krx_regime_bar_source,
        load_maintenance,
    )

    cp = tmp_path / "kospi_index_history.json"
    _settled_cache(cp)
    krx_calls: list[str] = []

    def krx_get_json(url, params, headers):
        krx_calls.append(params["basDd"])
        return _krx_payload(params["basDd"], _kis_bar({"20261006": 6941.39, "20261007": 6803.9,
                                                        "20261008": 6625.93}[params["basDd"]]))

    kis_client = _FakeKisClient(lambda params: {"output2": [
        _kis_row("20261008", 6625.93), _kis_row("20261007", 6803.9), _kis_row("20261006", 6941.39)]})
    src = build_kis_krx_regime_bar_source(
        kis_client, krx_get_json, "KRXKEY", cache_path=cp, lookback_cal_days=6,
        retry_window_trading_days=10, revise_recent_trading_days=3,
    )
    src("20261010")
    first = load_maintenance(cp)
    assert first["cursor"] == "20261010"
    assert first["last_call"]["maintenance"] == "ran"
    # None 재시도 창(10-04·05·09) = KIS 범위 1콜, 개정 창 = KRX 3콜(KRX 가 다 주면 KIS 기준은 안 부른다).
    assert first["last_call"]["calls"] == {"kis": 1, "krx": 3}
    assert len(kis_client.calls) == 1 and krx_calls == ["20261006", "20261007", "20261008"]

    src("20261010")   # 같은 커서(2분 뒤 다음 desk_sections 실행)
    second = load_maintenance(cp)
    assert second["cursor"] == "20261010"
    assert second["last_call"]["maintenance"] == "skipped"
    assert second["last_call"]["calls"] == {}
    assert len(kis_client.calls) == 1 and len(krx_calls) == 3   # 네트워크 0

    src("20261011")   # 다음 커서 → 다시 한 번
    assert load_maintenance(cp)["last_call"]["maintenance"] == "ran"


def test_a_failed_reference_leaves_the_cursor_unmarked_so_the_next_call_retries(tmp_path):
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_kis_krx_regime_bar_source,
        load_maintenance,
    )

    cp = tmp_path / "kospi_index_history.json"
    _settled_cache(cp)

    def krx_get_json(url, params, headers):
        return {"OutBlock_1": []}   # KRX 미공개(빈 응답)

    state = {"fail": True}

    def kis_respond(params):
        if state["fail"]:
            raise RuntimeError("timeout")
        return {"output2": [_kis_row("20261008", 6625.93), _kis_row("20261007", 6803.9),
                            _kis_row("20261006", 6941.39)]}

    kis_client = _FakeKisClient(kis_respond)
    src = build_kis_krx_regime_bar_source(
        kis_client, krx_get_json, "KRXKEY", cache_path=cp, lookback_cal_days=6,
        retry_window_trading_days=0, revise_recent_trading_days=3,
    )
    src("20261010")
    assert "cursor" not in load_maintenance(cp)   # 기준(KRX 빈 응답 → KIS 실패) 미해결 → 표지 없음
    state["fail"] = False
    src("20261010")
    maintenance = load_maintenance(cp)
    assert maintenance["cursor"] == "20261010" and maintenance["last_call"]["maintenance"] == "ran"


def test_missing_dates_are_fetched_even_when_the_cursor_is_marked(tmp_path):
    """표지는 '이미 받은 날짜를 다시 부르는 일'만 건너뛴다 — 캐시에 없는 날짜는 매 호출 받는다."""
    from stockbot.markets.kr.market_context.krx_index_history import (
        build_kis_krx_regime_bar_source,
        load_cache,
        load_maintenance,
        save_cache,
    )

    cp = tmp_path / "kospi_index_history.json"
    save_cache(cp, {"20261006": _kis_bar(6941.39), "20261007": _kis_bar(6803.9)}, idx_name="코스피",
               maintenance={"cursor": "20261009"})
    kis_client = _FakeKisClient(lambda params: {"output2": [_kis_row("20261008", 6625.93)]})

    def krx_get_json(url, params, headers):
        raise AssertionError("no revision under a marked cursor")

    src = build_kis_krx_regime_bar_source(
        kis_client, krx_get_json, "KRXKEY", cache_path=cp, lookback_cal_days=3,
        retry_window_trading_days=10, revise_recent_trading_days=3,
    )
    src("20261009")
    assert load_cache(cp)["20261008"] == _kis_bar(6625.93)
    last = load_maintenance(cp)["last_call"]
    assert last["maintenance"] == "skipped" and last["calls"] == {"kis": 1}
