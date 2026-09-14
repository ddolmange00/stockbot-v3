"""KIS 실시간 미국 지수·섹터 provider 단위 테스트 (SH-8.14-A) — 네트워크 0.

응답 픽스처는 2026-07-22 **실응답 그대로**다(모듈 docstring §실응답 확정에 근거 기록). 지어낸
필드명을 테스트로 굳히지 않기 위해 실덤프 필드만 쓴다.
"""
from __future__ import annotations

import pytest

from stockbot.markets.us.sources.kis_us_realtime import (
    US_INDEX_SPECS,
    US_MARKET_TAG,
    US_QUOTE_PATH,
    US_QUOTE_TR,
    US_SECTOR_SPECS,
    KisUsRealtimeProvider,
    UsQuoteSnapshot,
    UsSymbolSpec,
    fetch_us_quotes,
    parse_us_quote,
)

_SPY = UsSymbolSpec("SPY", "AMS", "S&P500 (SPY)", ref=748.00, lo=290.0, hi=1950.0)

# 2026-07-22 실응답(SPY@AMS) — 필드명·값 그대로.
_SPY_PAYLOAD = {
    "output": {
        "rsym": "DAMSSPY", "zdiv": "4", "base": "742.0900", "pvol": "50422324",
        "last": "748.0000", "sign": "2", "diff": "5.9100", "rate": "+0.80",
        "tvol": "18318811", "tamt": "14070899428", "ordy": "매도불가",
    },
    "rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다.",
}


class _StubClient:
    """``query`` 계약만 흉내내는 스텁(주문 능력 없음). 호출 파라미터를 기록한다."""

    def __init__(self, responses: dict[str, object] | None = None, raises: bool = False) -> None:
        self._responses = responses or {}
        self._raises = raises
        self.calls: list[dict[str, str]] = []

    def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> object:
        self.calls.append({"tr_id": tr_id, "path": path, **params})
        if self._raises:
            raise RuntimeError("boom")
        return self._responses.get(params["SYMB"], {})


# ── 파싱 ────────────────────────────────────────────────────────────────────────────────
def test_parse_uses_last_and_base_not_diff():
    """등락은 ``last - base`` 파생이다 — KIS ``diff`` 는 부호 없는 절대값이라 신뢰하지 않는다."""
    q = parse_us_quote(_SPY_PAYLOAD, _SPY)
    assert q is not None
    assert q.symbol == "SPY"
    assert q.current == pytest.approx(748.00)
    assert q.prev_close == pytest.approx(742.09)
    assert q.change == pytest.approx(5.91)
    # KIS 자신의 rate="+0.80" 과 일치해야 한다(파생이 벤더 값을 재현하는지 = 필드 해석 검증).
    assert q.change_pct == pytest.approx(0.80, abs=0.01)
    assert q.market == US_MARKET_TAG


def test_parse_derives_negative_change_when_sign_field_says_down():
    """하락일: ``diff`` 가 절대값(0.0300)이어도 부호는 last<base 로 정확히 음수가 나온다.

    2026-07-22 XLRE@AMS 실응답 형태(sign="5" · diff="0.0300" · last 45.20 < base 45.23).
    """
    spec = UsSymbolSpec("XLRE", "AMS", "리츠", ref=45.20, lo=17.0, hi=118.0)
    q = parse_us_quote(
        {"output": {"rsym": "DAMSXLRE", "last": "45.2000", "base": "45.2300",
                    "diff": "0.0300", "sign": "5", "rate": "-0.07"}},
        spec,
    )
    assert q is not None
    assert q.change == pytest.approx(-0.03)
    assert q.change_pct == pytest.approx(-0.07, abs=0.01)


def test_parse_rejects_empty_fields_from_wrong_excd():
    """EXCD 오류 = ``rt_cd=0`` 인데 전 필드 빈 문자열(QQQ@AMS 실측). 성공으로 오독하면 안 된다."""
    spec = UsSymbolSpec("QQQ", "AMS", "나스닥100", ref=708.56, lo=270.0, hi=1850.0)
    payload = {"output": {"rsym": "", "last": "", "base": "", "diff": "", "sign": ""},
               "rt_cd": "0", "msg1": "정상처리 되었습니다."}
    assert parse_us_quote(payload, spec) is None


def test_parse_rejects_rsym_mismatch():
    """다른 종목이 실려 오면 폐기한다(코스닥 실사고 재발 차단 1차 장치)."""
    payload = {"output": {"rsym": "DAMSXLK", "last": "180.7190", "base": "175.7100"}}
    assert parse_us_quote(payload, _SPY) is None


def test_parse_accepts_when_rsym_absent():
    """``rsym`` 을 안 실어 오면 그 검사만 건너뛴다 — 없는 필드로 값을 버리지 않는다."""
    q = parse_us_quote({"output": {"last": "748.0000", "base": "742.0900"}}, _SPY)
    assert q is not None and q.current == pytest.approx(748.00)


def test_parse_rejects_price_outside_expected_band():
    """값 범위 밖 = 다른 종목이 실려 온 것(KIS 는 틀린 요청에도 그럴듯한 값을 준 전례)."""
    spec = UsSymbolSpec("XLK", "AMS", "기술", ref=180.72, lo=69.0, hi=470.0)
    payload = {"output": {"rsym": "DAMSXLK", "last": "748.0000", "base": "742.0900"}}
    assert parse_us_quote(payload, spec) is None


@pytest.mark.parametrize("bad", [None, {}, {"output": None}, {"output": []}, "x"])
def test_parse_rejects_malformed_payload(bad):
    assert parse_us_quote(bad, _SPY) is None


def test_parse_rejects_nonpositive_price():
    payload = {"output": {"rsym": "DAMSSPY", "last": "0", "base": "742.0900"}}
    assert parse_us_quote(payload, _SPY) is None


# ── 심볼 계약 (EXCD·밴드는 실측 근거가 있어야 한다) ─────────────────────────────────────────
def test_symbol_specs_declare_verified_excd():
    """EXCD 는 심볼마다 확인된 값이다 — QQQ 만 NAS, 나머지는 AMS(2026-07-22 전수 실측)."""
    by_symbol = {s.symb: s for s in (*US_INDEX_SPECS, *US_SECTOR_SPECS)}
    assert by_symbol["QQQ"].excd == "NAS"
    assert {s.excd for s in US_SECTOR_SPECS} == {"AMS"}
    assert by_symbol["SPY"].excd == "AMS"
    assert by_symbol["DIA"].excd == "AMS"


def test_sector_specs_cover_all_eleven_spdr():
    assert {s.symb for s in US_SECTOR_SPECS} == {
        "XLK", "XLF", "XLE", "XLV", "XLI", "XLY", "XLP", "XLU", "XLRE", "XLB", "XLC",
    }


def test_expected_band_contains_its_own_reference_value():
    """밴드는 실측 기준값을 반드시 포함한다 — 포함 못 하면 배선 즉시 전량 폐기된다."""
    for spec in (*US_INDEX_SPECS, *US_SECTOR_SPECS):
        assert spec.lo < spec.ref < spec.hi, spec.symb


# ── fetch (부분 성공·honest blank) ──────────────────────────────────────────────────────
def test_fetch_uses_documented_tr_and_params():
    client = _StubClient({"SPY": _SPY_PAYLOAD})
    fetch_us_quotes(client, (_SPY,))
    assert client.calls == [{"tr_id": US_QUOTE_TR, "path": US_QUOTE_PATH,
                             "AUTH": "", "EXCD": "AMS", "SYMB": "SPY"}]


def test_fetch_keeps_partial_success():
    """한 종목이 실패해도 나머지는 살린다(부분 성공 = 성공)."""
    spec_b = UsSymbolSpec("XLK", "AMS", "기술", ref=180.72, lo=69.0, hi=470.0)
    client = _StubClient({"SPY": _SPY_PAYLOAD, "XLK": {"output": {"last": "", "base": ""}}})
    snap = fetch_us_quotes(client, (_SPY, spec_b))
    assert [q.symbol for q in snap.quotes] == ["SPY"]
    assert snap.fetched_at_utc is not None
    assert snap.blank_reason is None


def test_fetch_all_failed_is_honest_blank():
    """전멸이면 값을 지어내지 않고 사유를 남긴다(조용한 빈 dict 폴백 금지)."""
    snap = fetch_us_quotes(_StubClient(raises=True), (_SPY,))
    assert snap.quotes == ()
    assert snap.fetched_at_utc is None
    assert snap.blank_reason and "사용 불가" in snap.blank_reason


def test_snapshot_invariant_value_and_time_travel_together():
    """정직 계약: 값이 있으면 관측시각이 있고, 없으면 사유가 있다(값+시각 동반 증명)."""
    ok = fetch_us_quotes(_StubClient({"SPY": _SPY_PAYLOAD}), (_SPY,))
    blank = fetch_us_quotes(_StubClient(raises=True), (_SPY,))
    for snap in (ok, blank):
        assert bool(snap.quotes) == (snap.fetched_at_utc is not None)
        assert bool(snap.quotes) == (snap.blank_reason is None)


# ── provider (마지막 포착값 보존 = 정직 계약의 본체) ────────────────────────────────────────
def _snap(fetched_at: str) -> UsQuoteSnapshot:
    q = parse_us_quote(_SPY_PAYLOAD, _SPY)
    assert q is not None
    return UsQuoteSnapshot(quotes=(q,), fetched_at_utc=fetched_at, source="kis", blank_reason=None)


def _blank() -> UsQuoteSnapshot:
    return UsQuoteSnapshot(quotes=(), fetched_at_utc=None, source="kis", blank_reason="실패")


def test_provider_keeps_last_good_with_original_timestamp():
    """조회 실패 시 마지막 성공값을 **그때의 시각 그대로** 낸다 — 현재시각으로 갱신하면 옛 값이
    방금 값으로 위장된다(owner 가 지적한 결함의 핵심)."""
    seq = [_snap("2026-07-22T05:00:00+00:00"), _blank(), _blank()]
    provider = KisUsRealtimeProvider(object(), fetch_index=lambda _c: seq.pop(0))
    assert provider.get_index().fetched_at_utc == "2026-07-22T05:00:00+00:00"
    for _ in range(2):
        again = provider.get_index()
        assert [q.symbol for q in again.quotes] == ["SPY"]
        assert again.fetched_at_utc == "2026-07-22T05:00:00+00:00"  # 갱신되지 않는다
        assert again.blank_reason is None


def test_provider_reports_blank_before_any_success():
    """한 번도 성공한 적 없으면 honest blank — 없는 값을 만들지 않는다."""
    provider = KisUsRealtimeProvider(object(), fetch_sectors=lambda _c: _blank())
    snap = provider.get_sectors()
    assert snap.quotes == () and snap.blank_reason == "실패"


def test_provider_axes_are_independent():
    """지수/섹터는 서로의 마지막 성공값을 오염시키지 않는다."""
    provider = KisUsRealtimeProvider(
        object(),
        fetch_index=lambda _c: _snap("2026-07-22T05:00:00+00:00"),
        fetch_sectors=lambda _c: _blank(),
    )
    assert provider.get_index().quotes
    assert provider.get_sectors().quotes == ()
