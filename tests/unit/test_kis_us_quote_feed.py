"""KIS overseas (US) quote feed tests (U2, no network).

Envelopes mirror the official open-trading-api field names VERBATIM (원칙 A·D — 불완전
mock 금지, us_flow/observe/research.md §2). 분기 테이블(원칙 H):
- fetch_us_quote: 정상 파싱 · last 결측/≤0 → 다음 거래소 · rt_cd≠0(KisApiError) 순회 ·
  전 거래소 실패 → None · excd 지정 시 단일 조회 · EXCD/TR/path 결선
- fetch_us_daily_bars: NEWEST-FIRST → 오름차순 · close≤0 행 필터 · 결측 행 skip ·
  DailyBar 계약 · honest-empty
- fetch_us_minute_bars: xymd/xhms(ET 축) 채택 · 오름차순 · KEYB pass-through
- build_us_quote_client: 계좌없는 client 생성 · 자격증명 부재 fail-closed
"""
from __future__ import annotations

import httpx
import pytest
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.kis.client import KisReadOnlyClient
from trade.shared.kis.config import KisConfigError
from trade.shared.kis.transport import KisApiError
from trade.shared.utils.env_loader import Settings

from us_trade.observe.providers.kis_us_quote_feed import (
    US_DAILY_PATH,
    US_DAILY_TR_ID,
    US_EXCHANGE_CODES,
    US_MINUTE_PATH,
    US_MINUTE_TR_ID,
    US_PRICE_PATH,
    US_PRICE_TR_ID,
    UsMinuteBar,
    UsQuote,
    build_us_quote_client,
    fetch_us_daily_bars,
    fetch_us_daily_bars_paged,
    fetch_us_minute_bars,
    fetch_us_quote,
)

PAPER_URL = "https://openapivts.koreainvestment.com:29443"


class _StubClient:
    """Duck-types the ``query(tr_id=, path=, params=)`` seam (test_holiday_calendar 관행).

    ``responses`` = per-call sequence: dict envelope → returned, Exception → raised.
    """

    def __init__(self, responses: list) -> None:
        self._responses = list(responses)
        self.calls: list[dict] = []

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        self.calls.append({"tr_id": tr_id, "path": path, "params": dict(params)})
        item = self._responses.pop(0)
        if isinstance(item, Exception):
            raise item
        return item


# Official HHDFS00000300 output — 11 fields verbatim (probe 2026-07-06: 11 fields).
_PRICE_OUTPUT = {
    "rsym": "DNASAAPL", "zdiv": "4", "base": "210.0100", "pvol": "48210000",
    "last": "212.4400", "sign": "2", "diff": "2.4300", "rate": "+1.16",
    "tvol": "52164000", "tamt": "11081234567", "ordy": "매수불가",
}


def _price_envelope(output: dict) -> dict:
    return {"rt_cd": "0", "msg_cd": "MCA00000", "output": output}


# ── fetch_us_quote ───────────────────────────────────────────────────────────────


def test_quote_parses_official_fields_first_exchange():
    stub = _StubClient([_price_envelope(_PRICE_OUTPUT)])
    quote = fetch_us_quote(stub, "aapl")
    assert quote == UsQuote(
        symbol="AAPL", excd="NAS", last=212.44, base=210.01, diff=2.43, rate=1.16,
        tvol=52164000.0, tamt=11081234567.0, zdiv=4, ordy="매수불가",
    )
    call = stub.calls[0]
    assert call["tr_id"] == US_PRICE_TR_ID and call["path"] == US_PRICE_PATH
    assert call["params"] == {"AUTH": "", "EXCD": "NAS", "SYMB": "AAPL"}


def test_quote_missing_last_falls_through_to_next_exchange():
    # Wrong-venue lookup answers rt_cd=0 with an empty last — must try the next EXCD.
    empty = dict(_PRICE_OUTPUT, last="")
    stub = _StubClient([_price_envelope(empty), _price_envelope(_PRICE_OUTPUT)])
    quote = fetch_us_quote(stub, "KO")
    assert quote is not None and quote.excd == "NYS"
    assert [c["params"]["EXCD"] for c in stub.calls] == ["NAS", "NYS"]


def test_quote_kis_error_falls_through_and_all_fail_returns_none():
    stub = _StubClient([
        KisApiError("no", rt_cd="1"), KisApiError("no", rt_cd="1"), KisApiError("no", rt_cd="1"),
    ])
    assert fetch_us_quote(stub, "AAPL") is None
    assert [c["params"]["EXCD"] for c in stub.calls] == list(US_EXCHANGE_CODES)


def test_quote_pinned_excd_queries_once():
    stub = _StubClient([KisApiError("no", rt_cd="1")])
    assert fetch_us_quote(stub, "AAPL", excd="NAS") is None
    assert len(stub.calls) == 1


# ── fetch_us_daily_bars ──────────────────────────────────────────────────────────


def _daily_row(xymd: str, close: str = "212.44") -> dict:
    return {
        "xymd": xymd, "clos": close, "sign": "2", "diff": "2.43", "rate": "+1.16",
        "open": "209.00", "high": "213.50", "low": "208.10", "tvol": "52164000",
        "tamt": "11081234567",
    }


def test_daily_bars_newest_first_to_ascending_dailybar_contract():
    envelope = {
        "rt_cd": "0",
        "output1": {"rsym": "DNASAAPL", "zdiv": "4", "nrec": "3"},
        "output2": [_daily_row("20260710"), _daily_row("20260709"), _daily_row("20260708")],
    }
    stub = _StubClient([envelope])
    bars = fetch_us_daily_bars(stub, "AAPL", end_yyyymmdd="20260710")
    assert [b.date for b in bars] == ["20260708", "20260709", "20260710"]
    assert bars[-1] == DailyBar(
        date="20260710", open=209.0, high=213.5, low=208.1, close=212.44, volume=52164000.0
    )
    call = stub.calls[0]
    assert call["tr_id"] == US_DAILY_TR_ID and call["path"] == US_DAILY_PATH
    assert call["params"]["GUBN"] == "0" and call["params"]["MODP"] == "1"
    assert call["params"]["BYMD"] == "20260710"


def test_daily_bars_filters_zero_close_and_malformed_rows():
    envelope = {
        "rt_cd": "0",
        "output2": [
            _daily_row("20260710"),
            _daily_row("20260709", close="0"),        # holiday zero-row (V2-observed)
            {"xymd": "bad-date", "clos": "1"},        # malformed date
            {"xymd": "20260707", "clos": "n/a"},      # unparsable close
        ],
    }
    stub = _StubClient([envelope])
    bars = fetch_us_daily_bars(stub, "AAPL", end_yyyymmdd="20260710")
    assert [b.date for b in bars] == ["20260710"]


def test_daily_bars_all_exchanges_empty_is_honest_empty():
    stub = _StubClient([{"rt_cd": "0", "output2": []}] * 3)
    assert fetch_us_daily_bars(stub, "ZZZZ", end_yyyymmdd="20260710") == []
    assert len(stub.calls) == 3


# ── fetch_us_daily_bars_paged (U3 — probe-measured BYMD cursor, P-U2-1) ──────────


def test_daily_paged_merges_inclusive_boundary_dedupe():
    # probe 2026-07-12: page at BYMD=oldest is boundary-INCLUSIVE (cursor row repeats)
    page1 = {"rt_cd": "0", "output2": [_daily_row("20260710"), _daily_row("20260709")]}
    page2 = {"rt_cd": "0", "output2": [_daily_row("20260709"), _daily_row("20260708")]}
    stub = _StubClient([page1, page2])
    bars = fetch_us_daily_bars_paged(
        stub, "AAPL", end_yyyymmdd="20260710", min_bars=3, excd="NAS"
    )
    assert [b.date for b in bars] == ["20260708", "20260709", "20260710"]  # dedupe=1행
    assert stub.calls[1]["params"]["BYMD"] == "20260709"  # cursor = previous oldest


def test_daily_paged_stops_on_no_progress():
    # server answers ONLY the cursor row (no older history): oldest == cursor means a
    # further page cannot reach anything new — must stop immediately, never loop
    page = {"rt_cd": "0", "output2": [_daily_row("20260710")]}
    stub = _StubClient([page] * 10)
    bars = fetch_us_daily_bars_paged(
        stub, "AAPL", end_yyyymmdd="20260710", min_bars=100, max_pages=6, excd="NAS"
    )
    assert [b.date for b in bars] == ["20260710"]
    assert len(stub.calls) == 1  # cursor made no backward progress — stop at page 1


def test_daily_paged_stops_at_min_bars():
    page1 = {"rt_cd": "0", "output2": [_daily_row("20260710"), _daily_row("20260709")]}
    stub = _StubClient([page1])
    bars = fetch_us_daily_bars_paged(
        stub, "AAPL", end_yyyymmdd="20260710", min_bars=2, excd="NAS"
    )
    assert len(bars) == 2 and len(stub.calls) == 1  # no second page requested


def test_daily_paged_empty_first_page_is_honest_empty():
    stub = _StubClient([{"rt_cd": "0", "output2": []}])
    assert (
        fetch_us_daily_bars_paged(
            stub, "ZZZZ", end_yyyymmdd="20260710", min_bars=10, excd="NAS"
        )
        == []
    )


# ── fetch_us_minute_bars ─────────────────────────────────────────────────────────


def _minute_row(xhms: str, khms: str) -> dict:
    return {
        "tymd": "20260710", "xymd": "20260710", "xhms": xhms,
        "kymd": "20260711", "khms": khms,
        "open": "212.00", "high": "212.50", "low": "211.80", "last": "212.10",
        "evol": "12345", "eamt": "2618000",
    }


def test_minute_bars_adopt_exchange_local_axis_ascending():
    envelope = {
        "rt_cd": "0",
        "output1": {"stim": "093000", "etim": "160000", "next": "1", "more": "1", "nrec": "2"},
        "output2": [_minute_row("100100", "230100"), _minute_row("100000", "230000")],
    }
    stub = _StubClient([envelope])
    bars = fetch_us_minute_bars(stub, "AAPL", nmin=1)
    # xymd/xhms (ET) adopted — NOT kymd/khms (KST projection).
    assert [(b.date, b.time) for b in bars] == [("20260710", "100000"), ("20260710", "100100")]
    assert bars[0] == UsMinuteBar(
        date="20260710", time="100000",
        open=212.0, high=212.5, low=211.8, close=212.1, volume=12345.0,
    )
    call = stub.calls[0]
    assert call["tr_id"] == US_MINUTE_TR_ID and call["path"] == US_MINUTE_PATH
    assert call["params"]["NMIN"] == "1" and call["params"]["NREC"] == "120"
    assert call["params"]["PINC"] == "1" and call["params"]["KEYB"] == ""


def test_minute_bars_keyb_cursor_passthrough():
    stub = _StubClient([{"rt_cd": "0", "output2": [_minute_row("100000", "230000")]}])
    fetch_us_minute_bars(stub, "AAPL", excd="NAS", include_prev_day=False, keyb="20260710093000")
    assert stub.calls[0]["params"]["KEYB"] == "20260710093000"
    assert stub.calls[0]["params"]["PINC"] == "0"


# ── build_us_quote_client ────────────────────────────────────────────────────────


def _settings(values: dict[str, str]) -> Settings:
    return Settings(values, source="test")


def test_builder_creates_account_less_client(tmp_path):
    settings = _settings({
        "KIS_ENV": "paper", "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k", "KIS_APP_SECRET": "s",
        "DATA_STATE_DIR": str(tmp_path),
    })
    transport = httpx.MockTransport(lambda req: httpx.Response(404, json={}))
    client = build_us_quote_client(settings, http=httpx.Client(transport=transport))
    assert isinstance(client, KisReadOnlyClient)
    # KisQuoteOnlyConfig is structurally account-less — balance/order impossible by shape.
    assert not getattr(client.config, "account_no", "")


def test_builder_fails_closed_without_credentials(tmp_path):
    settings = _settings({"KIS_ENV": "paper", "DATA_STATE_DIR": str(tmp_path)})
    with pytest.raises(KisConfigError):
        build_us_quote_client(settings)
