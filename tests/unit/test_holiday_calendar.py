"""KR 거래일 캘린더(B-1-6① — KIS CTCA0903R) 테스트.

probe 실측 envelope 형태(scripts/probe_kis_holiday.py 2026-06-13)를 그대로 모사:
output rows = [{"bass_dt","wday_dvsn_cd","bzdy_yn","tr_day_yn","opnd_yn","sttl_day_yn"}, ...]
개장 권위 필드 = opnd_yn (tr_day_yn은 주말에도 Y — probe가 잡은 함정).
"""
from __future__ import annotations

from datetime import UTC, datetime

from stockbot.shared.kis.holiday_calendar import KrTradingCalendar, parse_holiday_rows

_NOW = datetime(2026, 6, 13, 1, 0, tzinfo=UTC)


def _row(d: str, opnd: str) -> dict:
    return {
        "bass_dt": d, "wday_dvsn_cd": "07", "bzdy_yn": opnd,
        "tr_day_yn": "Y", "opnd_yn": opnd, "sttl_day_yn": opnd,
    }


def _envelope(*rows: dict) -> dict:
    return {"rt_cd": "0", "msg_cd": "KIOK0500", "output": list(rows)}


class _StubClient:
    """query 1회 호출당 envelope 1개 반환(호출 횟수 기록). exc 지정 시 매번 raise."""

    def __init__(self, envelope: dict | None = None, exc: Exception | None = None):
        self._envelope = envelope if envelope is not None else _envelope()
        self._exc = exc
        self.calls = 0

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        self.calls += 1
        if self._exc is not None:
            raise self._exc
        return self._envelope


# --------------------------- parse_holiday_rows (pure) ---------------------------

def test_parse_probe_shape():
    out = parse_holiday_rows(_envelope(_row("20260613", "N"), _row("20260615", "Y")))
    assert out == {"20260613": False, "20260615": True}


def test_parse_tolerates_malformed_rows():
    env = {"rt_cd": "0", "output": [
        "not-a-dict", {"bass_dt": "bad", "opnd_yn": "Y"}, {"bass_dt": "20260615"},
        {"bass_dt": "20260616", "opnd_yn": "Y"},
    ]}
    assert parse_holiday_rows(env) == {"20260616": True}


def test_parse_non_list_output_is_empty():
    assert parse_holiday_rows({"rt_cd": "1", "output": None}) == {}
    assert parse_holiday_rows({}) == {}


# --------------------------- is_open_day ---------------------------

def test_is_open_day_open_and_closed():
    cal = KrTradingCalendar(
        _StubClient(_envelope(_row("20260613", "N"), _row("20260615", "Y"))),
        now_fn=lambda: _NOW,
    )
    assert cal.is_open_day("20260613") is False  # 토 휴장
    assert cal.is_open_day("20260615") is True   # 월 개장


def test_is_open_day_unknown_on_fetch_failure():
    client = _StubClient(exc=RuntimeError("EGW02006-ish"))
    cal = KrTradingCalendar(client, now_fn=lambda: _NOW)
    assert cal.is_open_day("20260615") is None  # 모름 — 소비자 fallback
    # 같은 거래일 재질의는 재호출하지 않는다(미지원 키 호출 폭풍 방지)
    assert cal.is_open_day("20260615") is None
    assert client.calls == 1


def test_failed_fetch_retries_on_next_trading_date():
    clock = {"now": _NOW}
    client = _StubClient(exc=RuntimeError("transient"))
    cal = KrTradingCalendar(client, now_fn=lambda: clock["now"])
    assert cal.is_open_day("20260615") is None
    assert client.calls == 1
    clock["now"] = datetime(2026, 6, 14, 1, 0, tzinfo=UTC)  # 거래일 변경 → 재시도 허용
    assert cal.is_open_day("20260615") is None
    assert client.calls == 2


def test_is_open_day_invalid_input_is_none():
    cal = KrTradingCalendar(_StubClient(), now_fn=lambda: _NOW)
    assert cal.is_open_day("2026-06-15") is None  # 비 YYYYMMDD
    assert cal.is_open_day("") is None


# --------------------------- open_days_between ---------------------------

def _week_envelope() -> dict:
    # 금(12) 개장 → 토/일 휴장 → 월~수(15~17) 개장
    return _envelope(
        _row("20260612", "Y"), _row("20260613", "N"), _row("20260614", "N"),
        _row("20260615", "Y"), _row("20260616", "Y"), _row("20260617", "Y"),
    )


def test_weekend_only_gap_is_zero():
    cal = KrTradingCalendar(_StubClient(_week_envelope()), now_fn=lambda: _NOW)
    # 금요봉 → 월요일: 사이(토·일) 개장일 0 → fresh 시맨틱
    assert cal.open_days_between("20260612", "20260615") == 0


def test_missed_open_days_counted():
    cal = KrTradingCalendar(_StubClient(_week_envelope()), now_fn=lambda: _NOW)
    # 금요봉 → 수요일: 사이 월·화 개장 2일 — dead-feed면 stale 시맨틱
    assert cal.open_days_between("20260612", "20260617") == 2


def test_empty_or_reversed_range_is_zero():
    cal = KrTradingCalendar(_StubClient(_week_envelope()), now_fn=lambda: _NOW)
    assert cal.open_days_between("20260615", "20260615") == 0
    assert cal.open_days_between("20260616", "20260615") == 0


def test_unknown_date_in_range_is_none():
    # 윈도에 20260616이 없음(중간 미지) → 부분 정보로 날조하지 않는다
    cal = KrTradingCalendar(
        _StubClient(_envelope(_row("20260612", "Y"), _row("20260615", "Y"))),
        now_fn=lambda: _NOW,
    )
    assert cal.open_days_between("20260612", "20260617") is None


def test_range_beyond_window_is_none():
    cal = KrTradingCalendar(_StubClient(_week_envelope()), now_fn=lambda: _NOW)
    assert cal.open_days_between("20260501", "20260615") is None  # 24일 윈도 초과


def test_fetch_failure_is_none():
    cal = KrTradingCalendar(_StubClient(exc=RuntimeError("down")), now_fn=lambda: _NOW)
    assert cal.open_days_between("20260612", "20260615") is None
