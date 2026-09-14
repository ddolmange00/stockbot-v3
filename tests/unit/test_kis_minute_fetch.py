"""KIS minute-bar pagination core tests (fetch_minute_series/_bars, common — fake fetch_page).

분기 테이블(원칙 H): 단일 페이지(stop_at 즉시) · 다중 페이지 concat+chronological ·
anchor 스테핑(oldest-1min) 정확성 · stop_at floor 정지 · empty 페이지 정지 ·
무-timestamp 페이지만 정지(무거래 0가 엣지 페이지는 통과해 older 실봉 복구) ·
max_pages cap · no-progress(seen-anchor) guard ·
경계 중복 dedup(safety net) · param builder 키셋(probe 확정) · max_pages<1 raise ·
**W3-T5 절단 반환 계약**(EMPTY_PAGE/PARSE_FAILED/MAX_PAGES/ANCHOR_STALLED × truncated_at ·
floor 도달=완결 · floor 미요청 빈 페이지=완결 · 어댑터 동일성 · 완결봉 규율 불변).

네트워크 없음: fetch_page는 주입된 fake. 코어는 순수.
"""
from __future__ import annotations

import pytest

from stockbot.markets.kr.feed.kis_minute_records import (
    MINUTE_CHART_PATH,
    TRUNCATION_ANCHOR_STALLED,
    TRUNCATION_EMPTY_PAGE,
    TRUNCATION_MAX_PAGES,
    TRUNCATION_PARSE_FAILED,
    build_minute_chart_params,
    fetch_minute_bars,
    fetch_minute_series,
)


def _row(date: str, hhmmss: str, o="100", h="110", low="90", prpr="105", vol="1000"):
    return {
        "stck_bsop_date": date, "stck_cntg_hour": hhmmss,
        "stck_oprc": o, "stck_hgpr": h, "stck_lwpr": low,
        "stck_prpr": prpr, "cntg_vol": vol,
    }


def _minutes(start_hhmm: str, end_hhmm: str) -> list[str]:
    """Inclusive HHMMSS list at 1-min steps, e.g. _minutes('0900','1000') -> 61 entries."""
    sh, sm = int(start_hhmm[:2]), int(start_hhmm[2:])
    eh, em = int(end_hhmm[:2]), int(end_hhmm[2:])
    start, end = sh * 60 + sm, eh * 60 + em
    return [f"{t // 60:02d}{t % 60:02d}00" for t in range(start, end + 1)]


class _RealisticEndpoint:
    """Mimics inquire-time-itemchartprice: ≤page_size bars at-or-below anchor, NEWEST-FIRST."""

    def __init__(self, times: list[str], *, page_size: int = 30, date: str = "20260601"):
        self._times = set(times)
        self._page_size = page_size
        self._date = date
        self.anchors: list[str] = []

    def __call__(self, anchor: str) -> dict:
        self.anchors.append(anchor)
        eligible = sorted((t for t in self._times if t <= anchor), reverse=True)
        page = eligible[: self._page_size]
        return {"output2": [_row(self._date, t) for t in page]}


class _ScriptedEndpoint:
    """Returns pre-built pages in order, then empty. For concat/dedup/stop edge cases."""

    def __init__(self, pages: list[dict]):
        self._pages = pages
        self.anchors: list[str] = []

    def __call__(self, anchor: str) -> dict:
        self.anchors.append(anchor)
        i = len(self.anchors) - 1
        return self._pages[i] if i < len(self._pages) else {"output2": []}


# -- param builder --------------------------------------------------------------------------

def test_build_minute_chart_params_probe_keyset():
    params = build_minute_chart_params("005930", "100000")
    assert params == {
        "FID_ETC_CLS_CODE": "",
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": "005930",
        "FID_INPUT_HOUR_1": "100000",
        "FID_PW_DATA_INCU_YN": "Y",
    }


def test_minute_chart_path_is_inquire_time():
    assert MINUTE_CHART_PATH.endswith("/inquire-time-itemchartprice")


# -- single page ----------------------------------------------------------------------------

def test_single_page_stops_when_oldest_at_floor():
    # 5 bars 09:56-10:00; floor 095600 == oldest -> one call only.
    ep = _RealisticEndpoint(_minutes("0956", "1000"))
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="095600")
    assert ep.anchors == ["100000"]
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == [
        "095600", "095700", "095800", "095900", "100000",
    ]


# -- multi-page concat + stepping -----------------------------------------------------------

def test_full_session_concat_chronological_and_anchor_stepping():
    # 09:00-10:00 = 61 bars, 30/page. Expect 3 calls with oldest-1min anchors, full set deduped.
    ep = _RealisticEndpoint(_minutes("0900", "1000"))
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    times = [b.timestamp.strftime("%H%M%S") for b in bars]
    assert times == _minutes("0900", "1000")        # chronological, complete, deduped
    assert len(times) == 61
    # page1 oldest=093100 -> next 093000; page2 oldest=090100 -> next 090000; page3 oldest=090000 floor.
    assert ep.anchors == ["100000", "093000", "090000"]


def test_max_pages_caps_call_count():
    ep = _RealisticEndpoint(_minutes("0900", "1000"))
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss=None, max_pages=2)
    assert len(ep.anchors) == 2          # capped before reaching the open
    assert len(bars) == 60               # two 30-bar pages, no overlap


# -- stop conditions ------------------------------------------------------------------------

def test_empty_page_stops_pagination():
    page = {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}
    ep = _ScriptedEndpoint([page])  # page 2 onward -> empty
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000")
    assert len(bars) == 2
    assert len(ep.anchors) == 2          # one real page + one empty probe -> stop


def test_all_malformed_page_stops_without_crashing():
    # rows present but every row unparseable -> cannot derive a safe next anchor -> stop.
    good = {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}
    junk = {"output2": ["nope", {"stck_bsop_date": "bad", "stck_cntg_hour": "xx"}]}
    ep = _ScriptedEndpoint([good, junk])
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss=None)
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095900", "100000"]
    assert len(ep.anchors) == 2          # fetched the junk page, then stopped (no 3rd)


def _zero(t: str) -> dict:
    """A no-trade minute: valid timestamp, 0-price OHLC (unusable bar) — KIS's live-edge form."""
    return _row("20260601", t, o="0", h="0", low="0", prpr="0", vol="0")


def test_no_trade_edge_page_pages_through_to_older_good_bars():
    # A live-edge page that is all no-trade (0-price OHLC) but has valid timestamps must NOT
    # truncate: the older real bars below it are still paged in (the bug this fixes — a symbol
    # quiet in the last minutes used to lose its whole earlier session).
    edge = {"output2": [_zero("100000"), _zero("095900")]}
    older = {"output2": [_row("20260601", "095800"), _row("20260601", "095700")]}
    ep = _ScriptedEndpoint([edge, older])
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss=None)
    times = [b.timestamp.strftime("%H%M%S") for b in bars]
    assert times == ["095700", "095800"]          # zero-price edge dropped, older bars recovered
    # edge oldest ts=095900 -> next anchor 095800 (older page) -> oldest 095700 -> 095600 -> empty.
    assert ep.anchors == ["100000", "095800", "095600"]


def test_no_trade_edge_page_does_not_warn_truncation(caplog):
    edge = {"output2": [_zero("100000"), _zero("095900")]}
    older = {"output2": [_row("20260601", "095800"), _row("20260601", "095700")]}
    ep = _ScriptedEndpoint([edge, older])
    with caplog.at_level("WARNING"):
        fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    # no-trade is benign paging-through, not corruption — no truncation warning.
    assert not any("stopping pagination early" in r.message for r in caplog.records)


def test_no_trade_edge_page_respects_stop_at_floor():
    # A no-trade page whose oldest timestamp is already at/below the floor stops there cleanly.
    edge = {"output2": [_zero("095700"), _zero("095600")]}    # oldest 095600 == floor
    ep = _ScriptedEndpoint([edge])
    bars = fetch_minute_bars(ep, anchor_hhmmss="095700", stop_at_hhmmss="095600")
    assert bars == []                              # all no-trade, nothing usable
    assert ep.anchors == ["095700"]                # floor reached on the no-trade page -> no 2nd call


def test_no_progress_anchor_breaks_loop():
    # An endpoint that ignores the anchor and always returns the same page would loop; the
    # seen-anchor guard breaks after the computed next anchor repeats.
    fixed = {"output2": [_row("20260601", "095900"), _row("20260601", "095800")]}

    calls = {"n": 0}

    def constant(anchor: str) -> dict:
        calls["n"] += 1
        return fixed

    bars = fetch_minute_bars(constant, anchor_hhmmss="100000", max_pages=14)
    assert calls["n"] == 2               # 100000 -> (oldest-1)=095700 -> 095700 repeats -> break
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095800", "095900"]


# -- dedup safety net (concatenated boundary) -----------------------------------------------

def test_boundary_duplicate_minute_deduped():
    # Two pages share 095900 (a boundary repeat a real endpoint shouldn't produce given the
    # oldest-1 step, but the parser dedups concatenated pages as a safety net).
    p1 = {"output2": [_row("20260601", "100000"), _row("20260601", "095900", prpr="105")]}
    p2 = {"output2": [_row("20260601", "095900", prpr="999"), _row("20260601", "095800")]}
    ep = _ScriptedEndpoint([p1, p2])
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000")
    times = [b.timestamp.strftime("%H%M%S") for b in bars]
    assert times == ["095800", "095900", "100000"]   # 095900 appears once
    # first-wins dedup keeps the page1 close after the chronological sort.
    dup = next(b for b in bars if b.timestamp.strftime("%H%M%S") == "095900")
    assert dup.close == 105.0


# -- guards ---------------------------------------------------------------------------------

def test_max_pages_below_one_raises():
    with pytest.raises(ValueError, match="max_pages"):
        fetch_minute_bars(lambda a: {"output2": []}, anchor_hhmmss="100000", max_pages=0)


def test_non_padded_anchor_raises():
    with pytest.raises(ValueError, match="anchor_hhmmss"):
        fetch_minute_bars(lambda a: {"output2": []}, anchor_hhmmss="90000")


def test_non_padded_stop_at_raises_not_silent_short_series():
    # "90000" (5-digit) would make the lexicographic floor compare terminate early; reject it.
    ep = _RealisticEndpoint(_minutes("0900", "1000"))
    with pytest.raises(ValueError, match="stop_at_hhmmss"):
        fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="90000")


def test_all_malformed_page_logs_truncation_warning(caplog):
    good = {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}
    junk = {"output2": ["nope", {"stck_bsop_date": "bad", "stck_cntg_hour": "xx"}]}
    ep = _ScriptedEndpoint([good, junk])
    with caplog.at_level("WARNING"):
        bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095900", "100000"]
    assert any("stopping pagination early" in r.message for r in caplog.records)


# ════════════ W3-T5: 절단 사실이 반환 계약에 실린다(fetch_minute_series) ════════════
#
# 구 거동: 빈 페이지·전행 파싱 실패·max_pages 소진에 break 한 뒤 **짧은 리스트를 플래그 없이 반환** →
# 호출부에서 완결 시리즈와 구분 불가 → 주문 경로(리테스트 확증·rescue 스톱)가 부분 커버리지를 완결처럼
# 소비. 이제 정지 사유와 커버리지 하한(truncated_at)이 반환값에 실린다.


def test_series_complete_when_floor_reached():
    ep = _RealisticEndpoint(_minutes("0900", "1000"))
    series = fetch_minute_series(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    assert series.truncation_reason is None and series.truncated is False
    assert series.truncated_at is None
    assert series.pages_fetched == 3
    assert series.requested_stop_at == "090000"
    assert len(series.bars) == 61


def test_series_empty_page_before_floor_is_truncated():
    # 09:40-10:00 만 서빙되고 그 아래는 빈 페이지 → floor(090000) 미도달 = 커버리지 하한 094000.
    ep = _RealisticEndpoint(_minutes("0940", "1000"))
    series = fetch_minute_series(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    assert series.truncation_reason == TRUNCATION_EMPTY_PAGE
    assert series.truncated_at == "094000"          # 이 아래가 결손
    assert series.bars[0].timestamp.strftime("%H%M%S") == "094000"
    assert series.pages_fetched == 2                # 실 페이지 1 + 빈 페이지 1


def test_series_empty_page_without_floor_is_complete():
    # floor 를 요청하지 않았으면 빈 페이지 = 역사 끝(정상 종료) — 거짓 절단 라벨 금지.
    page = {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}
    ep = _ScriptedEndpoint([page])
    series = fetch_minute_series(ep, anchor_hhmmss="100000", stop_at_hhmmss=None)
    assert series.truncation_reason is None
    assert len(series.bars) == 2


def test_series_empty_first_page_reports_anchor_as_floor():
    ep = _ScriptedEndpoint([])                       # 첫 페이지부터 빈손
    series = fetch_minute_series(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    assert series.bars == ()
    assert series.truncation_reason == TRUNCATION_EMPTY_PAGE
    assert series.truncated_at == "100000"          # 봉이 없으면 정지 anchor 가 유일한 정직 경계


def test_series_parse_failed_page_is_truncated():
    good = {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}
    junk = {"output2": ["nope", {"stck_bsop_date": "bad", "stck_cntg_hour": "xx"}]}
    ep = _ScriptedEndpoint([good, junk])
    series = fetch_minute_series(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    assert series.truncation_reason == TRUNCATION_PARSE_FAILED
    assert series.truncated_at == "095900"
    assert series.pages_fetched == 2


def test_series_max_pages_is_truncated():
    ep = _RealisticEndpoint(_minutes("0900", "1000"))
    series = fetch_minute_series(
        ep, anchor_hhmmss="100000", stop_at_hhmmss="090000", max_pages=2
    )
    assert series.truncation_reason == TRUNCATION_MAX_PAGES
    assert series.pages_fetched == 2
    assert series.truncated_at == series.bars[0].timestamp.strftime("%H%M%S")


def test_series_anchor_stalled_is_truncated():
    fixed = {"output2": [_row("20260601", "095900"), _row("20260601", "095800")]}
    series = fetch_minute_series(
        lambda _a: fixed, anchor_hhmmss="100000", stop_at_hhmmss="090000", max_pages=14
    )
    assert series.truncation_reason == TRUNCATION_ANCHOR_STALLED
    assert series.truncated_at == "095800"
    assert series.pages_fetched == 2


def test_bars_adapter_matches_series_bars():
    # 얇은 어댑터 = 같은 페이지네이션 1구현(기존 호출부 호환). 다만 무결성은 버린다.
    ep1 = _RealisticEndpoint(_minutes("0940", "1000"))
    ep2 = _RealisticEndpoint(_minutes("0940", "1000"))
    series = fetch_minute_series(ep1, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    bars = fetch_minute_bars(ep2, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    assert bars == list(series.bars)
    assert series.truncation_reason == TRUNCATION_EMPTY_PAGE   # 어댑터 쪽에는 남지 않는 사실


def test_truncated_series_still_obeys_confirmed_bar_discipline():
    # 절단은 완결봉 규율과 직교 — 잘린 시리즈여도 fetch 시점 forming 봉은 여전히 제외된다.
    from datetime import datetime

    from stockbot.markets.kr.calendar.market_session import KST
    from stockbot.markets.kr.feed.kis_minute_records import confirmed_minute_bars

    ep = _RealisticEndpoint(_minutes("0940", "1000"))
    series = fetch_minute_series(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    fetched_at = datetime(2026, 6, 1, 10, 0, 30, tzinfo=KST)
    confirmed = confirmed_minute_bars(series.bars, fetched_at=fetched_at, market="KR")
    assert series.truncation_reason == TRUNCATION_EMPTY_PAGE
    assert [b.timestamp.strftime("%H%M%S") for b in confirmed][-1] == "095900"  # 10:00 = forming


# -- 실측 형상 재현: 커버리지가 세션 도중(14:02)에서 끝난 KR 1분 시리즈 -------------------
#
# 실측(2026-09-05 read-only 감사, minute_gap_census): KR chart_series 1m 355개 중 8개가 15:20 이전에
# 끝난다 — 007340@2026-08-21 은 09:00~14:02(303봉). 저장 파일의 as_of(05:03:09Z = 14:03 KST)를 보면
# 그 파일 자체는 "14:03 에 fetch 해서 14:02 까지 받은" 정상 스냅샷이며 페이지네이터 절단의 증거가
# 아니다(정직 표기). 아래는 **같은 형상**(세션은 15:30 까지인데 커버리지는 14:02 에서 끝남)을
# 페이지네이터가 만들어냈을 때 그것이 플래그 없이 완결처럼 반환되지 않음을 잠근다.
# 봉 값은 위 실파일에서 그대로 가져왔다.

_REAL_007340_TAIL = [
    ("135900", 45000.0, 45200.0, 45000.0, 45050.0, 401.0),
    ("140000", 45050.0, 45150.0, 44850.0, 44850.0, 1331.0),
    ("140100", 44850.0, 44900.0, 44800.0, 44800.0, 456.0),
    ("140200", 44800.0, 45100.0, 44800.0, 44850.0, 466.0),
]


def test_real_shape_coverage_ends_midsession_is_flagged():
    rows = [
        _row("20260821", t, o=str(o), h=str(h), low=str(low), prpr=str(c), vol=str(v))
        for t, o, h, low, c, v in _REAL_007340_TAIL
    ]
    # 15:30 앵커에서 페이지백 → 14:02 아래로는 엔드포인트가 빈손(=커버리지가 세션 도중 끝남).
    ep = _ScriptedEndpoint([{"output2": list(reversed(rows))}])
    series = fetch_minute_series(ep, anchor_hhmmss="153000", stop_at_hhmmss="090000")
    assert [b.timestamp.strftime("%H%M%S") for b in series.bars] == [
        "135900", "140000", "140100", "140200",
    ]
    # 핵심: 09:00 을 요청했는데 13:59 까지밖에 못 받았다는 사실이 반환값에 남는다.
    assert series.truncation_reason == TRUNCATION_EMPTY_PAGE
    assert series.truncated_at == "135900"
    assert series.requested_stop_at == "090000"
