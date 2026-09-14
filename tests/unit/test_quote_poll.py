"""시세 폴 루프(QL) 테스트 — 워커가 러너 없이 데스크 시세를 채우는 경로.

잠그는 불변식:
  · **응답 필드 그대로**: 등락·등락률은 KIS 값이고 우리가 계산하지 않는다. 부호는 ``prdy_vrss_sign``
    으로 확정한다(원본이 절대값을 담아도 안전).
  · **날조 0**: 현재가 없으면 행을 만들지 않고, 기준가 계산과 어긋나면 값을 고치지 않고 플래그만.
  · **2단 폴**: 장외에는 기본 폴 0(콜 낭비 0) · "보는 중" 마커는 TTL 로 자동 만료.
  · **부분 갱신**: 이번에 못 받은 종목의 옛 값을 지우지 않는다(화면이 "N분 전"이라 말할 수 있게).
"""
from __future__ import annotations

from datetime import UTC, date, datetime, timedelta

import pytest

import stockbot.analysis.quote_poll as quote_poll
from stockbot.analysis.quote_poll import (
    ACTIVE_INTERVAL_SEC,
    BASE_INTERVAL_SEC,
    MAX_TARGETS,
    QuoteTarget,
    collect_targets,
    expected_kr_display_session,
    fetch_kr_quote,
    is_us_regular_session,
    load_active_watches,
    next_due,
    parse_kr_quote,
    poll_once,
    quotes_snapshot,
    read_quotes,
    stale_after_sec,
    write_watch_marker,
)
from stockbot.shared.paths import quote_poll_path, quote_watch_dir

_OPEN = datetime(2026, 8, 5, 1, 30, tzinfo=UTC)    # 10:30 KST 수요일 = 장중
_CLOSED = datetime(2026, 8, 5, 20, 0, tzinfo=UTC)  # 05:00 KST 목요일 = 장외
_ISO = "2026-08-05T01:30:00+00:00"


def _output(**over) -> dict:
    base = {
        "stck_prpr": "246000", "prdy_vrss": "3500", "prdy_vrss_sign": "2",
        "prdy_ctrt": "1.44", "stck_sdpr": "242500",
    }
    base.update(over)
    return base


def _daily_row(day: str, close: str) -> dict:
    value = float(close)
    return {
        "stck_bsop_date": day,
        "stck_oprc": str(value - 500),
        "stck_hgpr": str(value + 500),
        "stck_lwpr": str(value - 1000),
        "stck_clpr": close,
        "acml_vol": "100000",
    }


def _minute_row(day: str, hhmmss: str, close: str, *, volume: str = "100") -> dict:
    return {
        "stck_bsop_date": day,
        "stck_cntg_hour": hhmmss,
        "stck_oprc": close,
        "stck_hgpr": close,
        "stck_lwpr": close,
        "stck_prpr": close,
        "cntg_vol": volume,
    }


class _Client:
    """계정 없는 quote 클라이언트 대역 — 호출 인자를 기록한다(주문 경로 부재 확인 포함)."""

    def __init__(self, outputs: dict[str, dict] | None = None, fail: set[str] = frozenset()):
        self.calls: list[dict] = []
        self._outputs = outputs or {}
        self._fail = fail

        class _Cfg:
            tr_ids = type(
                "T",
                (),
                {
                    "price": "FHKST01010100",
                    "daily_chart": "FHKST03010100",
                    "daily_minute_chart": "FHKST03010230",
                },
            )()

        self.config = _Cfg()

    def query(self, *, tr_id, path, params):
        symbol = params["FID_INPUT_ISCD"]
        self.calls.append({
            "tr_id": tr_id, "path": path, "symbol": symbol,
            "market_div": params["FID_COND_MRKT_DIV_CODE"],
        })
        if symbol in self._fail:
            raise RuntimeError("KIS 오류")
        return {"output": self._outputs.get(symbol, _output())}


class _BulkClient(_Client):
    """30종목 멀티시세 대역 — 요청된 서로 다른 심볼을 모두 돌려준다."""

    def query(self, *, tr_id, path, params):
        if path != quote_poll._KR_BULK_PATH:
            return super().query(tr_id=tr_id, path=path, params=params)
        symbols = [
            params[f"FID_INPUT_ISCD_{index}"]
            for index in range(1, quote_poll._KR_BULK_MAX_SYMBOLS + 1)
            if f"FID_INPUT_ISCD_{index}" in params
        ]
        self.calls.append({
            "tr_id": tr_id,
            "path": path,
            "symbols": symbols,
            "market_divs": {
                params[f"FID_COND_MRKT_DIV_CODE_{index}"]
                for index in range(1, len(symbols) + 1)
            },
        })
        return {"output": [{
            "inter_shrn_iscd": symbol,
            "inter2_prpr": "246000",
            "inter2_prdy_vrss": "3500",
            "prdy_vrss_sign": "2",
            "prdy_ctrt": "1.44",
            "inter2_prdy_clpr": "242500",
            "inter2_oprc": "243000",
            "acml_vol": "1000",
        } for symbol in symbols]}


# ── 파싱 ─────────────────────────────────────────────────────────────────────


def test_change_fields_come_from_the_response_not_our_math():
    quote = parse_kr_quote("005930", _output(), session="REGULAR", now_iso=_ISO)
    assert (quote.price, quote.change, quote.change_pct) == (246000.0, 3500.0, 1.44)
    assert quote.prev_close == 242500.0
    assert quote.currency == "KRW"
    assert quote.consistency_flag is None


def test_sign_code_decides_direction_even_if_the_magnitude_is_absolute():
    """실측 규약(형제 파서와 동일): 원본이 절대값을 담아도 부호 코드가 방향을 정한다."""
    down = parse_kr_quote(
        "005930", _output(stck_prpr="239000", prdy_vrss="3500", prdy_vrss_sign="5",
                          prdy_ctrt="1.44", stck_sdpr="242500"),
        session="REGULAR", now_iso=_ISO,
    )
    assert (down.change, down.change_pct) == (-3500.0, -1.44)
    flat = parse_kr_quote(
        "005930", _output(prdy_vrss="0", prdy_vrss_sign="3", prdy_ctrt="0"),
        session="REGULAR", now_iso=_ISO,
    )
    assert (flat.change, flat.change_pct) == (0.0, 0.0)


def test_unknown_sign_discards_the_value_instead_of_calling_it_zero():
    quote = parse_kr_quote(
        "005930", _output(prdy_vrss_sign="9"), session="REGULAR", now_iso=_ISO,
    )
    assert quote.price == 246000.0
    assert quote.change is None and quote.change_pct is None


def test_missing_price_yields_no_row():
    assert parse_kr_quote("005930", {"stck_prpr": "0"}, session="REGULAR", now_iso=_ISO) is None
    assert parse_kr_quote("005930", {}, session="REGULAR", now_iso=_ISO) is None


def test_inconsistent_percent_is_flagged_but_the_response_value_is_kept():
    """응답이 권위 — 어긋남은 고치지 않고 말한다(권리락 등 실제 사유가 있을 수 있다)."""
    quote = parse_kr_quote(
        "005930", _output(prdy_ctrt="9.99"), session="REGULAR", now_iso=_ISO,
    )
    assert quote.change_pct == 9.99
    assert "어긋남" in quote.consistency_flag


def test_fetch_uses_the_price_tr_and_survives_an_api_error():
    client = _Client(fail={"000660"})
    ok = fetch_kr_quote(client, "005930", session="REGULAR", now_iso=_ISO)
    assert ok.symbol == "005930"
    assert client.calls[0]["tr_id"] == "FHKST01010100"
    assert client.calls[0]["path"].endswith("/quotations/inquire-price")
    assert fetch_kr_quote(client, "000660", session="REGULAR", now_iso=_ISO) is None


def test_kr_quote_uses_unified_krx_nxt_market_code():
    client = _Client()
    quote = fetch_kr_quote(client, "005930", session="REGULAR", now_iso=_ISO)
    assert quote is not None
    assert client.calls[0]["market_div"] == "UN"
    assert quote.source == "kis_inquire_price_unified_krx_nxt"


def test_kr_unified_quote_labels_verified_nxt_activity_but_not_a_static_close():
    nxt = parse_kr_quote(
        "005930", _output(acml_vol="823", stck_oprc="241500"),
        session="OFF_HOURS", now_iso="2026-08-05T23:00:05+00:00",  # 08:00 KST
    )
    assert nxt.session == "NXT"
    assert nxt.session_prices == {"NXT": 246000.0}
    # NXT(장전 포함) 정석: 직전 완료 정규장 종가(= stck_sdpr 전일 종가) 대비 %.
    assert nxt.regular_close == 242500.0
    assert nxt.session_change_pct == pytest.approx((246000.0 / 242500.0 - 1.0) * 100.0)
    closed = parse_kr_quote(
        "005930", _output(acml_vol="0", stck_oprc="0"),
        session="OFF_HOURS", now_iso="2026-08-05T23:00:05+00:00",
    )
    assert closed.session == "OFF_HOURS"
    assert closed.session_prices == {"CLOSE": 246000.0}
    # 정적 장외 종가는 그 자체가 완료 정규장 종가. 세션 등락은 없다.
    assert closed.regular_close == 246000.0
    assert closed.session_change_pct is None


def test_kr_nxt_without_base_price_does_not_invent_session_change():
    """전일 종가(기준가) 없으면 등락%를 지어내지 않는다 — 화면이 '미확보'로 말하게 둔다."""
    nxt = parse_kr_quote(
        "282330",
        _output(
            stck_prpr="141100", prdy_vrss="7600", prdy_ctrt="5.69",
            stck_sdpr="", acml_vol="1200", stck_oprc="140000",
        ),
        session="OFF_HOURS", now_iso="2026-08-06T23:21:00+00:00",  # 08:21 KST
    )
    assert nxt is not None
    assert nxt.session == "NXT"
    assert nxt.regular_close is None
    assert nxt.session_change_pct is None
    assert nxt.prev_close is None


@pytest.mark.parametrize("session,last", [("DAY", 311.11), ("PRE", 309.18), ("AFTER", 312.92)])
def test_us_extended_session_change_always_uses_latest_regular_close(session, last):
    current = type("T", (), {
        # KIS diff/rate의 기준가가 세션마다 달라도 표시용 세션 등락률의 기준은 정규장 종가다.
        "last": last, "diff": 3.54, "rate": 1.14, "session": session,
        "session_prices": {"REGULAR": 312.93}, "regular_close": 312.93,
    })()
    from stockbot.analysis.quote_poll import fetch_us_quote_row
    quote = fetch_us_quote_row(
        lambda _symbol: current, "AAPL", session=session, now_iso=_ISO,
        prior={"session_prices": {"AFTER": 999.0}, "regular_close": 999.0},
    )
    assert quote.session == session
    assert quote.session_prices == {"REGULAR": 312.93, session: last}
    assert quote.regular_close == 312.93
    assert quote.session_change_pct == pytest.approx((last / 312.93 - 1.0) * 100.0)


def test_us_regular_quote_does_not_turn_the_moving_price_into_a_completed_close():
    current = type("T", (), {
        "last": 315.10, "diff": 2.17, "rate": 0.69, "session": "REGULAR",
        "regular_close": 312.93, "session_prices": {"REGULAR": 312.93},
    })()
    from stockbot.analysis.quote_poll import fetch_us_quote_row

    quote = fetch_us_quote_row(lambda _symbol: current, "AAPL", session="REGULAR", now_iso=_ISO)

    assert quote.price == 315.10
    assert quote.regular_close == 312.93
    assert quote.change_pct == 0.69


def test_us_extended_quote_without_verified_regular_close_has_no_change_percent():
    current = type("T", (), {
        # diff/rate/base의 세션별 기준 의미는 검증되지 않았으므로 정규장 종가 대용으로 쓰지 않는다.
        "last": 311.20, "diff": 1.20, "rate": 0.39, "session": "PRE",
        "regular_close": None, "session_prices": {"PRE": 311.20},
    })()
    from stockbot.analysis.quote_poll import fetch_us_quote_row

    quote = fetch_us_quote_row(lambda _symbol: current, "AAPL", session="PRE", now_iso=_ISO)

    assert quote.regular_close is None
    assert quote.session_change_pct is None


def test_us_quote_does_not_mix_an_old_session_ladder_into_a_new_observation():
    current = type("T", (), {
        "last": 311.20, "diff": 1.20, "rate": 0.39, "session": "PRE",
        "regular_close": 309.75,
        "session_prices": {"REGULAR": 309.75, "PRE": 311.20},
    })()
    from stockbot.analysis.quote_poll import fetch_us_quote_row

    quote = fetch_us_quote_row(
        lambda _symbol: current, "AAPL", session="PRE", now_iso=_ISO,
        prior={"session_prices": {"DAY": 300.0, "AFTER": 305.0}, "regular_close": 305.0},
    )

    assert quote.session_prices == {"REGULAR": 309.75, "PRE": 311.20}


# ── 대상 선정 ────────────────────────────────────────────────────────────────


def test_targets_are_deduped_and_prioritised_holdings_first():
    kept, reasons = collect_targets(
        holdings=["005930"], targets=["005930", "000660"], watchlist=["035720"],
    )
    assert [item.symbol for item in kept] == ["005930", "000660", "035720"]
    assert kept[0].source == "HOLDING"      # 같은 종목이면 더 높은 우선순위가 이긴다
    assert reasons == []


def test_targets_keep_kr_and_us_market_identity_independently():
    kept, reasons = collect_targets(
        holdings=["005930"],
        us_holdings=["INHD"],
        us_targets=["INHD", "AAPL"],
        us_watchlist=["AAPL"],
    )

    assert [(item.market, item.symbol, item.source) for item in kept] == [
        ("KR", "005930", "HOLDING"),
        ("US", "INHD", "HOLDING"),
        ("US", "AAPL", "TARGET"),
    ]
    assert reasons == []


def test_over_the_cap_is_reported_not_silently_dropped():
    watch = [f"{index:06d}" for index in range(MAX_TARGETS + 5)]
    kept, reasons = collect_targets(watchlist=watch)
    assert len(kept) == MAX_TARGETS
    assert reasons and "상한" in reasons[0]


def test_active_view_symbols_do_not_consume_the_base_budget():
    kept, _ = collect_targets(
        watchlist=["005930", "000660"], active=[QuoteTarget("005930", "KR", "ACTIVE_VIEW")],
    )
    assert [item.symbol for item in kept] == ["000660"]


# ── "보는 중" 마커 ───────────────────────────────────────────────────────────


def test_watch_marker_is_one_file_per_symbol_and_expires(tmp_path):
    write_watch_marker(tmp_path, "005930", "KR", now=_OPEN)
    write_watch_marker(tmp_path, "005930", "KR", now=_OPEN)     # 재발행 = TTL 연장
    assert len(list(quote_watch_dir(tmp_path).glob("*.json"))) == 1
    assert [item.symbol for item in load_active_watches(tmp_path, now=_OPEN)] == ["005930"]
    # 화면을 닫으면(재발행 중단) TTL 만료 → 대상에서 빠지고 마커도 지워진다.
    later = _OPEN + timedelta(seconds=300)
    assert load_active_watches(tmp_path, now=later) == []
    assert list(quote_watch_dir(tmp_path).glob("*.json")) == []


def test_watch_marker_rejects_unsafe_targets(tmp_path):
    for symbol, market in (("../etc", "KR"), ("005930", "XX"), ("", "KR")):
        with pytest.raises(ValueError):
            write_watch_marker(tmp_path, symbol, market)


# ── 폴 ───────────────────────────────────────────────────────────────────────


def test_poll_writes_quotes_and_records_the_session(tmp_path):
    client = _Client()
    result = poll_once(
        state_dir=tmp_path, kr_client=client, holdings=["005930"], watchlist=["000660"],
        now=_OPEN,
    )
    assert (result.fetched, result.kr_session) == (2, True)
    document = read_quotes(tmp_path)
    assert document["quotes"]["KR_005930"]["change_pct"] == 1.44
    assert document["quotes"]["KR_005930"]["poll_source"] == "HOLDING"
    assert document["session"]["kr_open"] is True
    assert quote_poll_path(tmp_path).is_file()


def test_large_watchlist_is_fully_polled_in_thirty_symbol_batches(tmp_path):
    symbols = [f"{index:06d}" for index in range(171)]
    client = _BulkClient()
    throttle_ticks: list[int] = []

    result = poll_once(
        state_dir=tmp_path,
        kr_client=client,
        watchlist=symbols,
        now=_OPEN,
        throttle_fn=lambda: throttle_ticks.append(1),
    )

    document = read_quotes(tmp_path)
    assert (result.attempted, result.fetched) == (171, 171)
    assert len(document["quotes"]) == 171
    assert len(client.calls) == 6
    assert [len(call["symbols"]) for call in client.calls] == [30, 30, 30, 30, 30, 21]
    assert all(call["market_divs"] == {"J"} for call in client.calls)
    assert len(throttle_ticks) == 6
    assert document["poll"]["kr_bulk_batches"] == 6
    assert document["poll"]["skipped_reasons"] == []
    assert all(row["poll_source"] == "WATCHLIST" for row in document["quotes"].values())


def test_off_hours_skips_the_base_poll_with_a_reason(tmp_path):
    client = _Client()
    result = poll_once(
        state_dir=tmp_path, kr_client=client, watchlist=["005930"], now=_CLOSED,
    )
    assert (result.fetched, result.attempted) == (0, 0)
    assert client.calls == []                      # 장외 = 콜 0
    assert any("장외" in reason for reason in result.skipped_reasons)


def test_off_hours_still_refreshes_a_watched_symbol_and_labels_it(tmp_path):
    """야간에 보는 화면이 텅 비지 않게 — 단 값에 '장외'를 각인한다."""
    write_watch_marker(tmp_path, "005930", "KR", now=_CLOSED)
    client = _Client()
    result = poll_once(state_dir=tmp_path, kr_client=client, now=_CLOSED)
    assert result.fetched == 1
    row = read_quotes(tmp_path)["quotes"]["KR_005930"]
    assert row["session"] == "CLOSED"
    assert row["status"] == "CLOSE"
    assert row["poll_source"] == "ACTIVE_VIEW"


def test_kr_display_phase_includes_nxt_until_20_without_changing_order_gate():
    assert expected_kr_display_session(datetime(2026, 8, 11, 23, 0, tzinfo=UTC)) == "NXT"
    assert expected_kr_display_session(datetime(2026, 8, 11, 23, 50, tzinfo=UTC)) == "CLOSED"
    assert expected_kr_display_session(datetime(2026, 8, 12, 6, 39, tzinfo=UTC)) == "REGULAR"
    assert expected_kr_display_session(datetime(2026, 8, 12, 6, 40, tzinfo=UTC)) == "NXT"
    assert expected_kr_display_session(datetime(2026, 8, 12, 10, 59, tzinfo=UTC)) == "NXT"
    assert expected_kr_display_session(datetime(2026, 8, 12, 11, 0, tzinfo=UTC)) == "CLOSED"


# ── 휴장일(DK-7 잔여) ────────────────────────────────────────────────────────
# 2026-08-17 = 광복절(토) 대체공휴일. 실사고: 요일만 보던 표시 세션이 휴장 평일에 REGULAR/NXT 를
# 내서 ①종일 KIS 시세를 폴하고 ②그 값이 LIVE/REGULAR 로 라벨됐다. "최근 완료 거래일"도 요일만 봐서
# 휴장일이 NXT 종가 영수증의 날짜로 각인될 수 있었다.
_KR_HOLIDAY_NOON = datetime(2026, 8, 17, 3, 0, tzinfo=UTC)   # KST 12:00(월·휴장)
_KR_OPEN_NOON = datetime(2026, 8, 18, 3, 0, tzinfo=UTC)      # KST 12:00(화·개장)


class _FakeKrCalendar:
    """주입용 거래일 캘린더 — 날짜별 ``is_open_day`` 판정을 고정한다(실 XKRX 의존 제거)."""

    def __init__(self, verdicts: dict[str, bool | None], *, raises: bool = False) -> None:
        self._verdicts = verdicts
        self._raises = raises
        self.asked: list[str] = []

    def is_open_day(self, yyyymmdd: str) -> bool | None:
        self.asked.append(yyyymmdd)
        if self._raises:
            raise RuntimeError("date out of calendar bounds")
        return self._verdicts.get(yyyymmdd)


def _use_calendar(monkeypatch, calendar) -> None:
    monkeypatch.setattr(quote_poll, "_kr_holiday_calendar_or_none", lambda: calendar)


def test_kr_display_session_is_closed_on_a_confirmed_exchange_holiday(monkeypatch):
    """휴장 평일은 시각과 무관하게 CLOSED — 개장 평일은 기존 판정 그대로(과차단 아님)."""
    calendar = _FakeKrCalendar({"20260817": False, "20260818": True})
    _use_calendar(monkeypatch, calendar)

    assert expected_kr_display_session(datetime(2026, 8, 16, 23, 30, tzinfo=UTC)) == "CLOSED"  # 08:30
    assert expected_kr_display_session(_KR_HOLIDAY_NOON) == "CLOSED"                           # 12:00
    assert expected_kr_display_session(datetime(2026, 8, 17, 9, 0, tzinfo=UTC)) == "CLOSED"    # 18:00
    assert expected_kr_display_session(datetime(2026, 8, 17, 23, 30, tzinfo=UTC)) == "NXT"     # 8/18 08:30
    assert expected_kr_display_session(_KR_OPEN_NOON) == "REGULAR"
    assert calendar.asked == ["20260817"] * 3 + ["20260818"] * 2


@pytest.mark.parametrize(
    "calendar_factory",
    [
        pytest.param(lambda: _FakeKrCalendar({"20260817": None}), id="unknown"),
        pytest.param(lambda: None, id="calendar-unavailable"),
        pytest.param(lambda: _FakeKrCalendar({}, raises=True), id="lookup-raises"),
    ],
)
def test_kr_display_session_keeps_the_weekday_fallback_when_the_day_is_not_confirmed_closed(
    monkeypatch, calendar_factory,
):
    """``is False``(확정 휴장)만 차단한다 — 모름·미가용·조회예외는 기존 요일 동작(날조 0).

    조회 예외까지 흡수하는 이유: XKRX 세션 범위는 구성 시점 기준 ±1년이라 장수 프로세스가 경계를
    넘으면 ``DateOutOfBounds`` 가 나는데, 전파시키면 시세 폴·화면 판독이 통째로 죽는다.
    """
    _use_calendar(monkeypatch, calendar_factory())
    assert expected_kr_display_session(_KR_HOLIDAY_NOON) == "REGULAR"


def test_base_kr_poll_makes_no_call_on_a_confirmed_holiday(tmp_path, monkeypatch):
    """휴장 종일 폴 낭비 차단 — 실사고 당일 50건씩 반복 폴하던 자리(콜 0 + 사유 각인)."""
    _use_calendar(monkeypatch, _FakeKrCalendar({"20260817": False, "20260818": True}))

    client = _Client()
    result = poll_once(
        state_dir=tmp_path, kr_client=client, holdings=["005930"], now=_KR_HOLIDAY_NOON,
    )
    assert (result.fetched, result.attempted) == (0, 0)
    assert client.calls == []
    assert result.kr_session is False
    assert any("장외" in reason for reason in result.skipped_reasons)

    open_client = _Client()
    open_result = poll_once(
        state_dir=tmp_path, kr_client=open_client, holdings=["005930"], now=_KR_OPEN_NOON,
    )
    assert open_result.fetched == 1 and open_result.kr_session is True
    assert [call["symbol"] for call in open_client.calls] == ["005930"]
    assert read_quotes(tmp_path)["quotes"]["KR_005930"]["session"] == "REGULAR"


def test_latest_completed_kr_date_skips_a_confirmed_holiday(monkeypatch):
    """"최근 완료 거래일"이 비거래일을 가리키지 않는다 — 모름이면 기존 직전 평일."""
    _use_calendar(
        monkeypatch, _FakeKrCalendar({"20260817": False, "20260814": True, "20260818": True}),
    )
    # 휴장일 20:10 — 옛 구현은 "오늘(휴장일)"을 완료 거래일이라 답했다.
    assert quote_poll._latest_completed_kr_date(
        datetime(2026, 8, 17, 11, 10, tzinfo=UTC)
    ) == date(2026, 8, 14)
    # 휴장 다음 거래일 07:00 — 옛 구현은 "직전 평일 = 휴장일"을 답했다.
    assert quote_poll._latest_completed_kr_date(
        datetime(2026, 8, 17, 22, 0, tzinfo=UTC)
    ) == date(2026, 8, 14)
    # 개장 평일 20:10 = 오늘(회귀 없음).
    assert quote_poll._latest_completed_kr_date(
        datetime(2026, 8, 18, 11, 10, tzinfo=UTC)
    ) == date(2026, 8, 18)

    _use_calendar(monkeypatch, None)  # 캘린더 미가용 = 모름 → 기존 요일 동작
    assert quote_poll._latest_completed_kr_date(
        datetime(2026, 8, 17, 22, 0, tzinfo=UTC)
    ) == date(2026, 8, 17)


def test_nxt_close_receipt_survives_a_holiday_instead_of_being_dated_to_it(tmp_path, monkeypatch):
    """휴장을 건너뛴 직전 개장일 영수증이 화면의 마지막 결정 기준으로 남는다.

    금요일(8/14) NXT 종가를 받은 뒤 휴장(8/17)을 지나 다음 거래일 새벽에 화면을 열면, 완료 거래일이
    8/14 여야 그 영수증이 승계된다. 옛 요일-only 구현은 완료일을 8/17(휴장)로 계산해 ①진짜 종가를
    승계하지 못하고 ②휴장일에 관측된 값이 있으면 그것을 "완료 세션 종가"로 각인했다.
    """
    _use_calendar(
        monkeypatch,
        _FakeKrCalendar({"20260814": True, "20260817": False, "20260818": True}),
    )
    regular_at = datetime(2026, 8, 14, 6, 0, tzinfo=UTC)   # 금 15:00 KST
    nxt_at = datetime(2026, 8, 14, 8, 0, tzinfo=UTC)       # 금 17:00 KST
    after_holiday = datetime(2026, 8, 17, 22, 0, tzinfo=UTC)  # 화(8/18) 07:00 KST

    poll_once(
        state_dir=tmp_path, holdings=["439090"], now=regular_at,
        kr_client=_Client(outputs={"439090": _output(
            stck_prpr="19600", stck_sdpr="19300", prdy_vrss="300", prdy_ctrt="1.55",
        )}),
    )
    poll_once(
        state_dir=tmp_path, holdings=["439090"], now=nxt_at,
        kr_client=_Client(outputs={"439090": _output(
            stck_prpr="18010", stck_sdpr="19300", prdy_vrss="1290", prdy_ctrt="6.68",
            prdy_vrss_sign="5", acml_vol="2000", stck_oprc="19500",
        )}),
    )

    projected = quotes_snapshot(tmp_path, now=after_holiday)["quotes"]["KR_439090"]
    assert projected["session"] == "NXT_CLOSE"
    assert projected["price"] == 18010
    assert projected["regular_close"] == 19600


def test_a_tick_observed_on_a_holiday_is_never_promoted_to_a_completed_session_close(
    tmp_path, monkeypatch,
):
    """이미 원장에 남은 휴장일 관측(실사고 당일 폴 산출)을 "완료 거래일 종가"로 승격하지 않는다."""
    from stockbot.shared.utils.atomic_json import write_json

    write_json(quote_poll_path(tmp_path), {
        "schema_version": quote_poll.QUOTE_POLL_SCHEMA_VERSION,
        "quotes": {"KR_439090": {
            "symbol": "439090", "market": "KR", "price": 18010.0, "prev_close": 19300.0,
            "change": -1290.0, "change_pct": -6.68, "currency": "KRW",
            "asof_utc": "2026-08-17T08:00:00+00:00", "session": "NXT",
            "source": "kis_inquire_price_nxt", "status": "LIVE",
            "session_prices": {"NXT": 18010.0, "REGULAR": 19600.0},
            "session_observed_at": {
                "NXT": "2026-08-17T08:00:00+00:00",     # 휴장일 17:00 KST 관측
                "REGULAR": "2026-08-17T06:00:00+00:00",
            },
            "regular_close": 19600.0, "expected_session": "NXT",
        }},
        "failures": {},
    })
    _use_calendar(
        monkeypatch, _FakeKrCalendar({"20260814": True, "20260817": False, "20260818": True}),
    )

    projected = quotes_snapshot(
        tmp_path, now=datetime(2026, 8, 17, 11, 10, tzinfo=UTC),  # 휴장일 20:10 KST
    )["quotes"]["KR_439090"]
    assert projected["session"] == "NXT"        # 종가로 승격되지 않는다(NXT_CLOSE 아님)
    assert projected["stale"] is True           # 표시 세션은 CLOSED 인데 행은 NXT = 낡음
    assert projected["display_expected_session"] == "CLOSED"


def test_quote_poll_reads_the_real_exchange_calendar_on_the_2026_08_17_holiday():
    """회귀 앵커: 주입 없이 **실 XKRX** 로도 대체공휴일이 닫히고 다음 거래일은 열린다."""
    assert quote_poll._kr_holiday_calendar_or_none() is not None  # 의존성 부재면 배선 회귀
    assert expected_kr_display_session(_KR_HOLIDAY_NOON) == "CLOSED"
    assert expected_kr_display_session(_KR_OPEN_NOON) == "REGULAR"
    assert quote_poll._latest_completed_kr_date(
        datetime(2026, 8, 17, 22, 0, tzinfo=UTC)  # 8/18 07:00 KST
    ) == date(2026, 8, 14)


def test_kr_holiday_calendar_is_constructed_once_per_process_even_when_unavailable(monkeypatch):
    """XKRX 구성은 첫 호출에 수 초 — 7초 주기 폴·매 화면 판독이 매번 재구성하면 안 된다."""
    builds = {"n": 0}

    def _build():
        builds["n"] += 1
        return None

    monkeypatch.setattr(quote_poll, "xkrx_calendar_or_none", _build)
    monkeypatch.setattr(quote_poll, "_kr_holiday_calendar", None)
    monkeypatch.setattr(quote_poll, "_kr_holiday_calendar_built", False)

    assert quote_poll._kr_holiday_calendar_or_none() is None
    assert quote_poll._kr_holiday_calendar_or_none() is None
    assert builds["n"] == 1
    assert quote_poll._kr_confirmed_holiday(date(2026, 8, 17)) is False


def test_nxt_base_poll_and_close_preserve_same_day_session_receipts(tmp_path):
    regular_at = datetime(2026, 8, 12, 6, 0, tzinfo=UTC)  # 15:00 KST
    nxt_at = datetime(2026, 8, 12, 8, 0, tzinfo=UTC)      # 17:00 KST
    closed_at = datetime(2026, 8, 12, 11, 10, tzinfo=UTC) # 20:10 KST
    regular_client = _Client(outputs={"439090": _output(
        stck_prpr="19600", stck_sdpr="19300", prdy_vrss="300", prdy_ctrt="1.55",
    )})
    poll_once(
        state_dir=tmp_path, kr_client=regular_client, holdings=["439090"], now=regular_at,
    )
    nxt_client = _Client(outputs={"439090": _output(
        stck_prpr="18010", stck_sdpr="19300", prdy_vrss="1290", prdy_ctrt="6.68",
        prdy_vrss_sign="5", acml_vol="2000", stck_oprc="19500",
    )})
    result = poll_once(
        state_dir=tmp_path, kr_client=nxt_client, holdings=["439090"], now=nxt_at,
    )
    assert result.kr_session is True and result.fetched == 1
    nxt = read_quotes(tmp_path)["quotes"]["KR_439090"]
    assert nxt["session"] == "NXT" and nxt["price"] == 18010
    assert nxt_client.calls[0]["market_div"] == "NX"
    assert nxt["regular_close"] == 19600
    assert nxt["session_prices"] == {"NXT": 18010, "REGULAR": 19600}

    # Base targets stop polling at 20:00.  The read projection must still close the last verified
    # 19:xx NXT receipt; it cannot require an active-view marker or a lucky post-close API call.
    projected_without_close_poll = quotes_snapshot(tmp_path, now=closed_at)["quotes"]["KR_439090"]
    assert projected_without_close_poll["session"] == "NXT_CLOSE"
    assert projected_without_close_poll["price"] == 18010
    assert projected_without_close_poll["stale"] is False

    write_watch_marker(tmp_path, "439090", "KR", now=closed_at)
    close_client = _Client(outputs={"439090": _output(
        stck_prpr="19600", stck_sdpr="19300", acml_vol="0", stck_oprc="0",
    )})
    poll_once(state_dir=tmp_path, kr_client=close_client, now=closed_at)
    closed = quotes_snapshot(tmp_path, now=closed_at)["quotes"]["KR_439090"]
    assert closed["session"] == "NXT_CLOSE" and closed["status"] == "CLOSE"
    assert closed["price"] == 18010 and closed["regular_close"] == 19600
    assert closed["stale"] is False


class _VenueSplitClient(_Client):
    """보드(J/NX)별로 다른 output 을 주는 대역 — 마감 조합 폴 검증용."""

    def __init__(self, by_div: dict[str, dict]):
        super().__init__()
        self._by_div = by_div

    def query(self, *, tr_id, path, params):
        div = params["FID_COND_MRKT_DIV_CODE"]
        self.calls.append({
            "tr_id": tr_id, "path": path, "symbol": params["FID_INPUT_ISCD"],
            "market_div": div,
        })
        return {"output": self._by_div[div]}


class _DatedCloseClient(_Client):
    """새벽 날짜지정 KRX 일봉 + NX 분봉 대역."""

    def __init__(self, nxt_rows: list[dict]):
        super().__init__()
        self._nxt_rows = nxt_rows

    def query(self, *, tr_id, path, params):
        self.calls.append({
            "tr_id": tr_id,
            "path": path,
            "symbol": params["FID_INPUT_ISCD"],
            "market_div": params["FID_COND_MRKT_DIV_CODE"],
            "date": params.get("FID_INPUT_DATE_1"),
        })
        if path == quote_poll.DAILY_CHART_PATH:
            return {"output2": [
                _daily_row("20260805", "246000"),
                _daily_row("20260804", "242500"),
            ]}
        if path == quote_poll.DAILY_MINUTE_CHART_PATH:
            return {"output2": self._nxt_rows}
        raise AssertionError(f"예상하지 못한 새벽 복원 TR: {path}")


def test_closed_evening_active_view_labels_the_nxt_print_against_todays_regular_close(tmp_path):
    """2026-08-26 066570 실사고 회귀 — 마감 후 UN 통합보드 현재가(=NXT 체결)가 CLOSED 종가로
    둔갑해 '전일 종가 대비'로 표시됐다. 조합 폴은 KRX 종가(J)와 NXT 종가(NX)를 분리 기록한다."""
    at = datetime(2026, 8, 26, 12, 11, tzinfo=UTC)  # 21:11 KST 수요일 = 마감(NXT 20:00 종료 후)
    write_watch_marker(tmp_path, "066570", "KR", now=at)
    client = _VenueSplitClient({
        "J": _output(  # 당일 KRX 정규장 종가 200,000 · 전일 200,500 · 공식 -0.25%
            stck_prpr="200000", stck_sdpr="200500", prdy_vrss="500",
            prdy_vrss_sign="5", prdy_ctrt="0.25",
        ),
        "NX": _output(  # 당일 NXT 종가 199,100 · 체결 검증 필드 존재
            stck_prpr="199100", acml_vol="1500", stck_oprc="200000",
        ),
    })
    result = poll_once(state_dir=tmp_path, kr_client=client, now=at)
    assert result.fetched == 1
    assert [call["market_div"] for call in client.calls] == ["J", "NX"]
    row = read_quotes(tmp_path)["quotes"]["KR_066570"]
    assert row["session"] == "NXT_CLOSE" and row["status"] == "CLOSE"
    assert row["price"] == 199100
    assert row["regular_close"] == 200000            # 분모 = 당일 정규장 종가(전일 아님)
    assert row["session_change_pct"] == pytest.approx(-0.45)
    assert (row["prev_close"], row["change_pct"]) == (200500.0, -0.25)  # 공식 당일 종가 대비
    assert row["session_prices"] == {"CLOSE": 200000, "NXT": 199100}

    # 더 신선한 NXT 체결이 오면 이전 저녁 영수증이 새 값을 덮지 않는다(merge carry 가드).
    later = datetime(2026, 8, 26, 12, 18, tzinfo=UTC)
    write_watch_marker(tmp_path, "066570", "KR", now=later)
    fresher = _VenueSplitClient({
        "J": _output(stck_prpr="200000", stck_sdpr="200500", prdy_vrss="500",
                     prdy_vrss_sign="5", prdy_ctrt="0.25"),
        "NX": _output(stck_prpr="199200", acml_vol="1600", stck_oprc="200000"),
    })
    poll_once(state_dir=tmp_path, kr_client=fresher, now=later)
    refreshed = read_quotes(tmp_path)["quotes"]["KR_066570"]
    assert refreshed["price"] == 199200
    assert refreshed["regular_close"] == 200000


def test_closed_dawn_active_view_recovers_date_bound_krx_and_nxt_close_once(tmp_path):
    """00~08시 스냅샷/NX 당일분봉을 쓰지 않고 직전 거래일 지정 TR로 복원.

    응답의 다음 날짜 placeholder·거래량 0 행은 있어도, 직전 거래일 15:40~19:59
    실체결 중 마지막 분봉만 NXT 종가가 된다. 복원한 CLOSE 영수증을 저장한 다음
    7초 폴은 일자지정 TR을 반복하지 않는다.
    """
    write_watch_marker(tmp_path, "066570", "KR", now=_CLOSED)  # 2026-08-06 05:00 KST
    client = _DatedCloseClient([
        _minute_row("20260806", "200000", "999999", volume="0"),  # 미래 placeholder
        _minute_row("20260805", "195900", "245000", volume="1754"),
        _minute_row("20260805", "195800", "244900", volume="738"),
        _minute_row("20260805", "153000", "111111", volume="999"),  # NXT 오후 창 전
    ])
    poll_once(state_dir=tmp_path, kr_client=client, now=_CLOSED)

    assert [call["market_div"] for call in client.calls] == ["J", "NX"]
    assert client.calls[0]["path"] == quote_poll.DAILY_CHART_PATH
    assert client.calls[1]["path"] == quote_poll.DAILY_MINUTE_CHART_PATH
    assert client.calls[0]["date"] <= "20260805"
    assert client.calls[1]["date"] == "20260805"
    row = read_quotes(tmp_path)["quotes"]["KR_066570"]
    assert row["session"] == "NXT_CLOSE" and row["status"] == "CLOSE"
    assert row["price"] == 245000 and row["regular_close"] == 246000
    assert row["prev_close"] == 242500
    assert row["change_pct"] == pytest.approx((246000 / 242500 - 1) * 100)
    assert row["session_change_pct"] == pytest.approx((245000 / 246000 - 1) * 100)
    assert row["session_observed_at"] == {
        "CLOSE": "2026-08-05T06:30:00+00:00",
        "NXT": "2026-08-05T10:59:00+00:00",
    }
    assert row["source"] == "kis_daily_krx_close_plus_nxt_minute"

    later = _CLOSED + timedelta(seconds=7)
    write_watch_marker(tmp_path, "066570", "KR", now=later)
    cached_client = _Client(outputs={"066570": _output(
        stck_prpr="246000", stck_sdpr="246000", prdy_vrss="0",
        prdy_vrss_sign="3", prdy_ctrt="0", acml_vol="0", stck_oprc="0",
    )})
    poll_once(state_dir=tmp_path, kr_client=cached_client, now=later)
    assert len(cached_client.calls) == 1
    assert cached_client.calls[0]["path"].endswith("/inquire-price")
    cached = read_quotes(tmp_path)["quotes"]["KR_066570"]
    assert cached["price"] == 245000 and cached["regular_close"] == 246000
    assert cached["session_observed_at"] == row["session_observed_at"]


def test_closed_dawn_dated_recovery_does_not_promote_zero_or_wrong_date_nxt(tmp_path):
    write_watch_marker(tmp_path, "066570", "KR", now=_CLOSED)
    client = _DatedCloseClient([
        _minute_row("20260806", "195900", "999999", volume="100"),
        _minute_row("20260805", "195900", "245000", volume="0"),
    ])
    poll_once(state_dir=tmp_path, kr_client=client, now=_CLOSED)

    row = read_quotes(tmp_path)["quotes"]["KR_066570"]
    assert row["session"] == "CLOSED" and row["price"] == 246000
    assert row["session_prices"] == {"CLOSE": 246000}
    assert row["session_observed_at"] == {"CLOSE": "2026-08-05T06:30:00+00:00"}
    assert row["source"] == "kis_daily_krx_close"


def test_nxt_unavailable_minor_stock_keeps_krx_close_as_typed_reference(tmp_path):
    class VenueClient(_Client):
        def query(self, *, tr_id, path, params):
            self.calls.append({
                "tr_id": tr_id, "path": path, "symbol": params["FID_INPUT_ISCD"],
                "market_div": params["FID_COND_MRKT_DIV_CODE"],
            })
            if params["FID_COND_MRKT_DIV_CODE"] == "NX":
                return {"output": {"stck_prpr": "0"}}
            return {"output": _output(
                stck_prpr="19600", stck_sdpr="19300", acml_vol="1000", stck_oprc="19400",
            )}

    at = datetime(2026, 8, 12, 8, 0, tzinfo=UTC)
    poll_once(state_dir=tmp_path, kr_client=VenueClient(), holdings=["439090"], now=at)
    document = read_quotes(tmp_path)
    row = document["quotes"]["KR_439090"]

    assert row["price"] == 19600 and row["session"] == "NXT_REFERENCE"
    assert row["status"] == "REFERENCE"
    assert document["failures"]["KR_439090"]["code"] == "NO_USABLE_QUOTE"
    assert quotes_snapshot(tmp_path, now=at)["quotes"]["KR_439090"]["stale"] is True


def test_nxt_bulk_omission_projects_same_day_regular_close_as_typed_reference(tmp_path):
    """NXT 미지원 종목 누락을 옛 LIVE/REGULAR 행으로 남겨 'N분 전 시세'라 부르지 않는다."""
    symbols = ["000001", "000002", "000003"]
    regular_at = datetime(2026, 8, 12, 6, 30, tzinfo=UTC)  # 15:30 KST
    nxt_at = datetime(2026, 8, 12, 8, 0, tzinfo=UTC)       # 17:00 KST
    poll_once(
        state_dir=tmp_path, kr_client=_BulkClient(), watchlist=symbols, now=regular_at,
    )

    class PartialNxtBulkClient(_BulkClient):
        def query(self, *, tr_id, path, params):
            payload = super().query(tr_id=tr_id, path=path, params=params)
            if path == quote_poll._KR_BULK_PATH and params["FID_COND_MRKT_DIV_CODE_1"] == "NX":
                payload["output"] = [
                    row for row in payload["output"]
                    if row["inter_shrn_iscd"] == symbols[0]
                ]
            return payload

    poll_once(
        state_dir=tmp_path, kr_client=PartialNxtBulkClient(), watchlist=symbols, now=nxt_at,
    )
    document = read_quotes(tmp_path)
    reference = document["quotes"]["KR_000002"]

    assert reference["price"] == 246000
    assert reference["regular_close"] == 246000
    assert reference["asof_utc"] == regular_at.isoformat()
    assert reference["session"] == "NXT_REFERENCE"
    assert reference["status"] == "REFERENCE"
    assert reference["change_pct"] == 1.44
    assert document["failures"]["KR_000002"]["code"] == "NO_USABLE_QUOTE"
    assert quotes_snapshot(tmp_path, now=nxt_at)["quotes"]["KR_000002"]["stale"] is True


def test_partial_failure_keeps_the_previous_value(tmp_path):
    poll_once(state_dir=tmp_path, kr_client=_Client(), watchlist=["005930"], now=_OPEN)
    first = read_quotes(tmp_path)["quotes"]["KR_005930"]
    later = _OPEN + timedelta(minutes=1)
    poll_once(
        state_dir=tmp_path, kr_client=_Client(fail={"005930"}), watchlist=["005930"], now=later,
    )
    kept = read_quotes(tmp_path)["quotes"]["KR_005930"]
    assert kept["asof_utc"] == first["asof_utc"]     # 지우지 않고 그대로 둔다(나이는 화면이 판정)
    failure = read_quotes(tmp_path)["failures"]["KR_005930"]
    assert failure["code"] == "NO_USABLE_QUOTE"


def test_us_missing_active_trade_persists_a_reason_instead_of_only_a_blank(tmp_path):
    write_watch_marker(tmp_path, "INHD", "US", now=_CLOSED)
    result = poll_once(
        state_dir=tmp_path, us_fetch_fn=lambda _symbol: None, now=_CLOSED,
    )

    assert result.attempted == 1 and result.fetched == 0
    failure = read_quotes(tmp_path)["failures"]["US_INHD"]
    assert failure["code"] == "NO_TRADE_THIS_SESSION"
    assert failure["expected_session"] == "AFTER"


def test_us_base_watchlist_polls_after_hours_without_polling_closed_kr_base(tmp_path):
    live = type("AfterQuote", (), {
        "last": 6.18,
        "base": 6.0,
        "diff": 0.18,
        "rate": 3.0,
        "session": "AFTER",
        "expected_session": "AFTER",
        "status": "LIVE",
        "session_prices": {"AFTER": 6.18},
        "regular_close": 6.05,
        "source": "kis_overseas_session_trade",
    })()
    client = _Client()
    calls: list[str] = []

    result = poll_once(
        state_dir=tmp_path,
        kr_client=client,
        us_fetch_fn=lambda symbol: calls.append(symbol) or live,
        watchlist=["005930"],
        us_watchlist=["INHD"],
        now=_CLOSED,
    )

    assert result.fetched == 1 and result.us_session is True
    assert calls == ["INHD"]
    assert client.calls == []
    document = read_quotes(tmp_path)
    assert document["quotes"]["US_INHD"]["session"] == "AFTER"
    assert document["session"]["us_phase"] == "AFTER"
    assert document["session"]["us_quote_active"] is True
    assert any("KR 기본 폴" in reason for reason in result.skipped_reasons)


def test_us_close_reference_keeps_price_and_failure_receipt(tmp_path):
    write_watch_marker(tmp_path, "INHD", "US", now=_CLOSED)
    reference = type("Reference", (), {
        "last": 6.63, "base": 6.40, "diff": 0.23, "rate": 3.59,
        "session": "CLOSED_REFERENCE", "expected_session": "AFTER",
        "status": "REFERENCE", "failure_code": "NO_TRADE_THIS_SESSION",
        "failure_reason": "expected AFTER, provider returned no trade",
        "session_prices": {"CLOSE": 6.63}, "regular_close": 6.63,
        "source": "kis_overseas_quote_close_reference",
    })()

    result = poll_once(
        state_dir=tmp_path, us_fetch_fn=lambda _symbol: reference, now=_CLOSED,
    )

    assert result.fetched == 1
    document = read_quotes(tmp_path)
    assert document["quotes"]["US_INHD"]["status"] == "REFERENCE"
    assert document["failures"]["US_INHD"]["code"] == "NO_TRADE_THIS_SESSION"


def test_snapshot_reclassifies_legacy_session_mismatch_without_rewriting_receipt(tmp_path):
    write_watch_marker(tmp_path, "PAA", "US", now=_CLOSED)
    legacy_reference = type("Reference", (), {
        "last": 24.59, "base": 24.59, "diff": 0.0, "rate": 0.0,
        "session": "CLOSED_REFERENCE", "expected_session": "AFTER",
        "status": "REFERENCE", "failure_code": "SESSION_MISMATCH",
        "failure_reason": "expected AFTER, provider returned REGULAR",
        "session_prices": {"CLOSE": 24.59}, "regular_close": 24.59,
        "source": "kis_overseas_quote_close_reference",
    })()
    poll_once(
        state_dir=tmp_path, us_fetch_fn=lambda _symbol: legacy_reference, now=_CLOSED,
    )

    persisted = read_quotes(tmp_path)["failures"]["US_PAA"]
    projected = quotes_snapshot(tmp_path, now=_CLOSED)["failures"]["US_PAA"]

    assert persisted["code"] == "SESSION_MISMATCH"
    assert projected["code"] == "NO_TRADE_THIS_SESSION"
    assert "애프터마켓 신규 체결 없음" in projected["detail"]
    assert "마지막 확인 체결은 정규장" in projected["detail"]


def test_us_unsupported_venue_is_a_typed_failure_not_a_generic_missing_price(tmp_path):
    write_watch_marker(tmp_path, "TEST", "US", now=_CLOSED)
    unavailable = type("Unavailable", (), {
        "last": None, "expected_session": "AFTER", "status": "UNAVAILABLE",
        "failure_code": "UNSUPPORTED_VENUE",
        "failure_reason": "ARCA 종목은 현재 provider 범위 밖입니다.",
        "source": "kis_overseas_quote",
    })()

    poll_once(
        state_dir=tmp_path, us_fetch_fn=lambda _symbol: unavailable, now=_CLOSED,
    )

    failure = read_quotes(tmp_path)["failures"]["US_TEST"]
    assert failure["code"] == "UNSUPPORTED_VENUE"
    assert "ARCA" in failure["detail"]


def test_throttle_hook_runs_before_every_call(tmp_path):
    ticks: list[int] = []
    poll_once(
        state_dir=tmp_path, kr_client=_Client(), watchlist=["005930", "000660"], now=_OPEN,
        throttle_fn=lambda: ticks.append(1),
    )
    assert len(ticks) == 2


# ── 신선도 투영 ──────────────────────────────────────────────────────────────


def test_snapshot_marks_stale_by_the_interval_that_produced_the_value(tmp_path):
    write_watch_marker(tmp_path, "005930", "KR", now=_OPEN)
    poll_once(state_dir=tmp_path, kr_client=_Client(), watchlist=["000660"], now=_OPEN)
    # 활성 조회 값은 7초 주기라 30초면 낡았고, 기본 폴 값(15초 주기)은 45초까지 신선하다.
    snapshot = quotes_snapshot(tmp_path, now=_OPEN + timedelta(seconds=30))
    assert snapshot["quotes"]["KR_005930"]["stale"] is True
    assert snapshot["quotes"]["KR_000660"]["stale"] is False
    assert snapshot["quotes"]["KR_000660"]["age_sec"] == 30.0


def test_us_microcap_and_large_move_are_visible_with_warning_not_invalid():
    low = quote_poll._validity({"market": "US", "price": 0.75, "change_pct": 5.0})
    mover = quote_poll._validity({"market": "US", "price": 6.63, "change_pct": 55.0})

    assert low["valid"] is True
    assert mover["valid"] is True
    assert "공시" in mover["warning_reason"]


def test_quote_marks_snapshot_exposes_only_valid_kr_marks(tmp_path):
    """surface 보강용 projection은 US·이상치 행을 섞지 않는다."""
    poll_once(state_dir=tmp_path, kr_client=_Client(), watchlist=["005930"], now=_OPEN)
    document = read_quotes(tmp_path)
    document["quotes"]["US_AAPL"] = {
        **document["quotes"]["KR_005930"],
        "symbol": "AAPL",
        "market": "US",
        "price": 220.0,
    }
    document["quotes"]["KR_000660"] = {
        **document["quotes"]["KR_005930"],
        "symbol": "000660",
        "price": -1.0,
    }
    from stockbot.shared.utils.atomic_json import write_json
    write_json(quote_poll_path(tmp_path), document)

    marks = quote_poll.quote_marks_snapshot(
        tmp_path, now=_OPEN + timedelta(seconds=30),
    )

    assert set(marks) == {"005930"}
    assert marks["005930"] == {
        "price": 246000.0,
        "asof": _ISO,
        "age_minutes": 0.5,
        "stale": False,
        "source": "quote_poll",
    }


def test_empty_snapshot_says_why(tmp_path):
    body = quotes_snapshot(tmp_path)
    assert body["quotes"] == {}
    assert "워커" in body["blank_reason"]


def test_stale_threshold_matches_the_producing_interval():
    assert stale_after_sec("ACTIVE_VIEW") == ACTIVE_INTERVAL_SEC * 3
    assert stale_after_sec("WATCHLIST") == BASE_INTERVAL_SEC * 3


def test_due_check_is_a_cheap_clock_comparison():
    assert next_due(None, 60.0, monotonic=10.0) is True
    assert next_due(10.0, 60.0, monotonic=40.0) is False
    assert next_due(10.0, 60.0, monotonic=71.0) is True


def test_us_session_window_uses_the_exchange_calendar_and_early_close():
    assert is_us_regular_session(datetime(2026, 8, 5, 14, 0, tzinfo=UTC)) is True    # 10:00 ET 수
    assert is_us_regular_session(datetime(2026, 8, 5, 21, 30, tzinfo=UTC)) is False  # 17:30 ET
    assert is_us_regular_session(datetime(2026, 8, 8, 14, 0, tzinfo=UTC)) is False   # 토요일
    assert is_us_regular_session(datetime(2026, 7, 3, 14, 0, tzinfo=UTC)) is False   # 독립기념일 대체휴장
    assert is_us_regular_session(datetime(2026, 11, 27, 17, 59, tzinfo=UTC)) is True  # 12:59 ET 조기폐장 직전
    assert is_us_regular_session(datetime(2026, 11, 27, 18, 0, tzinfo=UTC)) is False  # 13:00 ET 조기폐장
