"""일자지정 분봉(FHKST03010230) 페이저 + 15분 리샘플 계약.

응답 모양은 2026-08-02 실측(005930 · read-only 3콜)을 그대로 재현한다: 요청 일자 1일치만,
1콜 120행, NEWEST-FIRST, 앵커를 페이지의 가장 오래된 라벨로 다시 부르면 그 경계행을 포함.
"""
from __future__ import annotations

from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

import pytest

from stockbot.markets.kr.feed.kis_daily_minute_records import (
    DAILY_MINUTE_PAGE_MAX_ROWS,
    build_daily_minute_chart_params,
    fetch_daily_minute_history,
    resample_minute_bars,
)
from stockbot.markets.kr.feed.kis_minute_records import MinuteBar

_KST = ZoneInfo("Asia/Seoul")


def _session_labels() -> list[str]:
    """09:00~15:19 연속 + 15:30 종가단일가 = 382 라벨(봉 시작 기준)."""
    labels = [
        f"{9 + (minute // 60):02d}{minute % 60:02d}00"
        for minute in range((15 - 9) * 60 + 20)
    ]
    labels.append("153000")
    return labels


def _prior_trading_day(date: str) -> str:
    day = datetime.strptime(date, "%Y%m%d") - timedelta(days=1)
    while day.weekday() >= 5:
        day -= timedelta(days=1)
    return day.strftime("%Y%m%d")


class _FakeMinuteApi:
    """FID_INPUT_DATE_1/HOUR_1 을 지키고 120행/콜로 자르는 KIS 재현 스텁.

    ⚠️ 실가동 발견(2026-08-02)을 그대로 재현한다: 요청일 행이 120개를 못 채우면 **전 거래일
    행으로 뒤를 채운다**. 이 성질이 없으면 날짜 경계 중복(거래량 이중 계상) 회귀를 못 잡는다.
    """

    def __init__(self, *, missing_dates: frozenset[str] = frozenset()) -> None:
        self.requests: list[tuple[str, str]] = []
        self._missing = missing_dates

    def _row(self, date: str, label: str) -> dict[str, str]:
        return {
            "stck_bsop_date": date,
            "stck_cntg_hour": label,
            "stck_oprc": "1000",
            "stck_hgpr": "1010",
            "stck_lwpr": "990",
            "stck_prpr": "1005",
            "cntg_vol": "10",
        }

    def __call__(self, date: str, anchor: str) -> dict:
        self.requests.append((date, anchor))
        if date in self._missing:
            return {"output2": []}
        trading = datetime.strptime(date, "%Y%m%d").weekday() < 5
        labels = (
            [label for label in _session_labels() if label <= anchor] if trading else []
        )
        page = [(date, label) for label in labels[-DAILY_MINUTE_PAGE_MAX_ROWS:]]
        filler_day = date
        while len(page) < DAILY_MINUTE_PAGE_MAX_ROWS:  # 전 거래일로 뒤를 채운다
            filler_day = _prior_trading_day(filler_day)
            if filler_day in self._missing:
                break
            room = DAILY_MINUTE_PAGE_MAX_ROWS - len(page)
            page = [
                (filler_day, label) for label in _session_labels()[-room:]
            ] + page
        return {"output2": [
            self._row(day, label) for day, label in reversed(page)  # NEWEST-FIRST
        ]}


def test_params_pin_the_trading_day_and_reject_a_non_date() -> None:
    params = build_daily_minute_chart_params(
        "005930", date_yyyymmdd="20260731", anchor_hhmmss="153000"
    )

    assert params == {
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": "005930",
        "FID_INPUT_HOUR_1": "153000",
        "FID_INPUT_DATE_1": "20260731",
        "FID_PW_DATA_INCU_YN": "Y",
        "FID_FAKE_TICK_INCU_YN": "N",
    }
    with pytest.raises(ValueError):
        build_daily_minute_chart_params("005930", date_yyyymmdd="2026-07-31", anchor_hhmmss="153000")


def test_one_trading_day_needs_four_calls_and_returns_the_whole_session() -> None:
    api = _FakeMinuteApi()

    bars = fetch_daily_minute_history(api, dates=["20260731"])

    assert len(api.requests) == 4  # 382행 / 120행 캡
    assert len(bars) == len(_session_labels())
    assert [bar.timestamp for bar in bars] == sorted(bar.timestamp for bar in bars)
    assert bars[0].timestamp == datetime(2026, 7, 31, 9, 0, tzinfo=_KST)
    assert bars[-1].timestamp == datetime(2026, 7, 31, 15, 30, tzinfo=_KST)


def test_five_trading_days_cost_twenty_calls_and_stay_chronological() -> None:
    api = _FakeMinuteApi()
    dates = ["20260727", "20260728", "20260729", "20260730", "20260731"]

    bars = fetch_daily_minute_history(api, dates=dates)

    assert len(api.requests) == 20
    assert {date for date, _ in api.requests} == set(dates)
    assert [request[0] for request in api.requests][:4] == ["20260731"] * 4  # 최신일 먼저
    assert len(bars) == len(dates) * len(_session_labels())
    assert [bar.timestamp for bar in bars] == sorted(bar.timestamp for bar in bars)


def test_recent_end_failure_propagates_but_older_failure_only_shortens_history() -> None:
    calls = {"n": 0}

    def failing_recent(date: str, anchor: str) -> dict:
        raise RuntimeError("KIS 500")

    with pytest.raises(RuntimeError):
        fetch_daily_minute_history(failing_recent, dates=["20260730", "20260731"])

    api = _FakeMinuteApi()

    def fail_older(date: str, anchor: str) -> dict:
        calls["n"] += 1
        if date == "20260730":
            raise RuntimeError("KIS 500")
        return api(date, anchor)

    bars = fetch_daily_minute_history(fail_older, dates=["20260730", "20260731"])

    assert bars, "최신 거래일 봉은 살아남아야 한다"
    assert {bar.timestamp.date() for bar in bars} == {datetime(2026, 7, 31).date()}


def test_a_non_trading_date_costs_one_call_and_contributes_no_bars() -> None:
    """휴장일을 요청하면 KIS 는 전 거래일 행으로만 응답한다 — 그 날짜 봉은 0개, 콜은 1회로 끝."""
    api = _FakeMinuteApi()

    bars = fetch_daily_minute_history(api, dates=["20260801"])  # 토요일

    assert bars == []
    assert len(api.requests) == 1


def test_empty_day_is_skipped_without_killing_the_other_days() -> None:
    api = _FakeMinuteApi(missing_dates=frozenset({"20260730"}))

    bars = fetch_daily_minute_history(api, dates=["20260730", "20260731"])

    assert {bar.timestamp.date() for bar in bars} == {datetime(2026, 7, 31).date()}


def _minute(hour: int, minute: int, *, close: float, volume: float) -> MinuteBar:
    return MinuteBar(
        timestamp=datetime(2026, 7, 31, hour, minute, tzinfo=_KST),
        open=close - 5, high=close + 10, low=close - 10, close=close, volume=volume,
    )


def test_fifteen_minute_bucket_aggregates_ohlcv_on_the_quarter_grid() -> None:
    bars = [
        _minute(9, 0, close=100, volume=1),
        _minute(9, 7, close=120, volume=2),
        _minute(9, 14, close=110, volume=3),
        _minute(9, 15, close=111, volume=4),
    ]

    out = resample_minute_bars(
        bars, minutes=15, now=datetime(2026, 7, 31, 16, 0, tzinfo=_KST)
    )

    assert [bar.timestamp.strftime("%H:%M") for bar in out] == ["09:00", "09:15"]
    first = out[0]
    assert first.open == bars[0].open           # 첫 봉 시가
    assert first.high == max(bar.high for bar in bars[:3])
    assert first.low == min(bar.low for bar in bars[:3])
    assert first.close == bars[2].close         # 마지막 봉 종가
    assert first.volume == 6                    # 1+2+3


def test_closing_auction_minute_keeps_its_own_bucket() -> None:
    bars = [_minute(15, 15, close=100, volume=1), _minute(15, 30, close=105, volume=9)]

    out = resample_minute_bars(
        bars, minutes=15, now=datetime(2026, 7, 31, 16, 0, tzinfo=_KST)
    )

    assert [bar.timestamp.strftime("%H:%M") for bar in out] == ["15:15", "15:30"]
    assert out[-1].volume == 9


def test_incomplete_bucket_is_never_emitted() -> None:
    bars = [
        _minute(9, 0, close=100, volume=1),
        _minute(9, 15, close=101, volume=1),
        _minute(9, 20, close=102, volume=1),
    ]

    out = resample_minute_bars(
        bars, minutes=15, now=datetime(2026, 7, 31, 9, 25, tzinfo=_KST)
    )

    # 09:15 구간은 09:30 에 끝난다 — 09:25 시점에는 진행 중이므로 방출 금지(look-ahead 차단).
    assert [bar.timestamp.strftime("%H:%M") for bar in out] == ["09:00"]

    later = resample_minute_bars(
        bars, minutes=15, now=datetime(2026, 7, 31, 9, 30, tzinfo=_KST)
    )
    assert [bar.timestamp.strftime("%H:%M") for bar in later] == ["09:00", "09:15"]


def test_resample_rejects_naive_now_and_non_divisor_windows() -> None:
    bars = [_minute(9, 0, close=100, volume=1)]

    with pytest.raises(ValueError):
        resample_minute_bars(bars, minutes=15, now=datetime(2026, 7, 31, 16, 0))
    with pytest.raises(ValueError):
        resample_minute_bars(
            bars, minutes=7, now=datetime(2026, 7, 31, 16, 0, tzinfo=_KST)
        )


def test_missing_minutes_do_not_fabricate_bars() -> None:
    """무거래로 행이 없는 분은 그냥 없다 — 그 구간은 존재하는 분들로만 만든다."""
    bars = [_minute(9, 0, close=100, volume=1), _minute(9, 13, close=104, volume=1)]

    out = resample_minute_bars(
        bars, minutes=15, now=datetime(2026, 7, 31, 10, 0, tzinfo=_KST)
    )

    assert len(out) == 1
    assert out[0].volume == 2
    assert out[0].close == 104


def test_paging_cursor_steps_past_the_inclusive_boundary_row() -> None:
    """실측: 앵커를 페이지 가장 오래된 라벨로 다시 부르면 그 행을 포함해 다시 준다 → 커서는 -1분."""
    api = _FakeMinuteApi()

    fetch_daily_minute_history(api, dates=["20260731"], max_pages_per_date=2)

    anchors = [anchor for _, anchor in api.requests]
    assert anchors[0] == "153000"
    first_page_oldest = datetime.strptime(anchors[1], "%H%M%S") + timedelta(minutes=1)
    assert first_page_oldest.strftime("%H%M%S") in _session_labels()


def test_prior_day_backfill_never_leaks_into_another_days_bars() -> None:
    """KIS 가 마지막 페이지를 전 거래일로 채워도 요청일 밖 행은 버린다(날짜 경계 오염 차단)."""
    api = _FakeMinuteApi()

    bars = fetch_daily_minute_history(api, dates=["20260731"])

    assert {bar.timestamp.strftime("%Y%m%d") for bar in bars} == {"20260731"}


def test_no_minute_is_counted_twice_across_adjacent_trading_days() -> None:
    """이중 계상 회귀 락: 같은 분이 두 날짜 요청에 모두 잡히면 15분봉 거래량이 부풀어 오른다.

    실사고(2026-08-02 실가동): 날짜 필터 없이 모으니 일봉 대비 거래량이 +10~26% 였다.
    """
    api = _FakeMinuteApi()
    dates = ["20260730", "20260731"]

    bars = fetch_daily_minute_history(api, dates=dates)

    stamps = [bar.timestamp for bar in bars]
    assert len(stamps) == len(set(stamps))
    assert len(bars) == len(dates) * len(_session_labels())
    per_day = {
        date: sum(1 for bar in bars if bar.timestamp.strftime("%Y%m%d") == date)
        for date in dates
    }
    assert per_day == {date: len(_session_labels()) for date in dates}
    # 요청일 행이 소진되는 페이지에서 멈춘다 = 하루 4콜(5번째 콜은 전날 반복분이라 무의미).
    assert len(api.requests) == len(dates) * 4
