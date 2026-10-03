"""S8 E-4c — KRX 일봉 정규화 (`python/stockbot_io/providers/kr/krx_daily.py`).

실 KRX 호출은 없다. fixture 는 현행 러너가 실측한 응답 모양(`OutBlock_1` · 문자열 값 ·
`ISU_CD`/`BAS_DD`/`TDD_*`/`ACC_TRD*`)을 그대로 흉내 낸 **가상 종목**이다.

이 파일이 고정하는 계약 넷:

1. 열 14개, 가격은 정수 틱 + `price_scale`
2. `ts_ns` = 거래일 정규장 개장(KST 09:00)의 손계산 epoch
3. `pit_available_at_ns` = 응답 수신 시각(거래일 00:00 도, 개장 시각도 아니다)
4. 선택 필드 결손 = `DEGRADED`(0 으로 채우지 않는다) · 체결 없는 종목(가격 0) = 커밋 제외
5. 기간 파티션 병합 = 기존 세대 유지 + 첫 관측 PIT 승계, 값이 달라진 같은 키는 거부
"""

from __future__ import annotations

import sys
from pathlib import Path
from typing import Any

import pytest

_PYTHON_ROOT = Path(__file__).resolve().parents[2] / "python"
if str(_PYTHON_ROOT) not in sys.path:
    sys.path.insert(0, str(_PYTHON_ROOT))

from stockbot_io.normalize.bars import (  # noqa: E402
    BARS_COLUMNS,
    BarConflictError,
    NormalizeError,
    merge_with_committed,
    session_open_ns,
)
from stockbot_io.providers.base import RawBatch, RawPayload, RawRequest  # noqa: E402
from stockbot_io.providers.kr.krx_daily import (  # noqa: E402
    ENDPOINTS,
    PROVIDER_ID,
    PROVIDER_VERSION,
    ROWS_KEY,
    KrxDailyProvider,
)

DATE = "2026-09-21"
BAS_DD = "20260921"
#: 손계산: 1970-01-01 → 2026-09-21 = 20,717일(56년 × 365일 + 윤일 14 + 263일).
#: KST(UTC+09:00) 09:00 = 같은 날 00:00 UTC 이므로 20,717 × 86,400초 × 1e9.
EXPECTED_TS_NS = 20_717 * 86_400 * 1_000_000_000
#: 응답이 도착한 시각(장 마감 뒤). 정규화가 이 값을 그대로 available_at 으로 쓴다.
FETCHED_AT_NS = EXPECTED_TS_NS + 9 * 3_600 * 1_000_000_000


def krx_row(symbol: str, **overrides: str) -> dict[str, str]:
    """KRX `sto/*_bydd_trd` 한 행(값은 전부 문자열)."""
    row = {
        "BAS_DD": BAS_DD,
        "ISU_CD": symbol,
        "ISU_NM": f"가상{symbol}",
        "MKT_NM": "KOSPI",
        "TDD_OPNPRC": "71,000",
        "TDD_HGPRC": "72,000",
        "TDD_LWPRC": "70,500",
        "TDD_CLSPRC": "71,500",
        "ACC_TRDVOL": "12,345",
        "ACC_TRDVAL": "880,000,000",
        "FLUC_RT": "0.70",
        "MKTCAP": "426,000,000,000,000",
    }
    row.update(overrides)
    return row


def batch(*boards: list[dict[str, str]], symbols: tuple[str, ...] | None = None) -> RawBatch:
    """보드별 응답 목록 → `RawBatch`(fetch 를 거치지 않고 정규화만 시험한다)."""
    payloads = tuple(
        RawPayload(
            endpoint=ENDPOINTS[index],
            params={"basDd": BAS_DD},
            body={ROWS_KEY: rows},
            sha256=f"{index:064x}",
            fetched_at_ns=FETCHED_AT_NS + index,
        )
        for index, rows in enumerate(boards)
    )
    return RawBatch(
        provider_id=PROVIDER_ID,
        version=PROVIDER_VERSION,
        request=RawRequest(market="KR", date_iso=DATE, symbols=symbols),
        payloads=payloads,
    )


@pytest.fixture
def provider() -> KrxDailyProvider:
    # client 는 정규화 경로에서 쓰이지 않는다(fetch 만 쓴다).
    return KrxDailyProvider("test-key", client=None)  # type: ignore[arg-type]


# ── 시각 ────────────────────────────────────────────────────────────────────


def test_session_open_is_the_hand_computed_kst_open() -> None:
    assert session_open_ns("KR", DATE) == EXPECTED_TS_NS
    # 00:00 위장 금지 — 개장 시각은 자정보다 9시간 뒤가 아니라 자정 UTC 와 같은 순간이다.
    assert EXPECTED_TS_NS % (86_400 * 10**9) == 0
    assert session_open_ns("US", DATE) == EXPECTED_TS_NS + (13 * 3_600 + 30 * 60) * 10**9


def test_unknown_market_has_no_invented_open() -> None:
    with pytest.raises(NormalizeError, match="market"):
        session_open_ns("JP", DATE)


# ── 14 열 ───────────────────────────────────────────────────────────────────


def test_three_symbols_normalize_to_the_bars_contract(provider) -> None:
    report = provider.normalize_report(
        batch(
            [krx_row("005930"), krx_row("000660", TDD_OPNPRC="180,000", TDD_HGPRC="182,000",
                                        TDD_LWPRC="179,000", TDD_CLSPRC="181,500")],
            [krx_row("035720", MKT_NM="KOSDAQ")],
        )
    )
    assert len(report.rows) == 3
    assert [row["instrument_id"] for row in report.rows] == ["000660", "005930", "035720"]

    for row in report.rows:
        assert tuple(row) == BARS_COLUMNS
        assert row["market"] == "KR"
        assert row["ts_ns"] == EXPECTED_TS_NS
        assert row["quality"] == "HEALTHY"
        assert row["source_id"] == "krx_openapi"
        assert row["revision"] == 0
        assert row["price_scale"] == 0
        assert all(isinstance(row[name], int) for name in ("open", "high", "low", "close"))

    samsung = next(row for row in report.rows if row["instrument_id"] == "005930")
    assert (samsung["open"], samsung["high"], samsung["low"], samsung["close"]) == (
        71_000,
        72_000,
        70_500,
        71_500,
    )
    assert samsung["volume"] == 12_345
    assert samsung["turnover"] == 880_000_000


def test_available_at_is_the_response_arrival_not_the_trading_date(provider) -> None:
    report = provider.normalize_report(batch([krx_row("005930")], [krx_row("035720")]))
    by_symbol = {row["instrument_id"]: row for row in report.rows}
    # payload 마다 자기 수신 시각을 쓴다 — 두 보드가 같은 순간에 도착하지 않는다.
    assert by_symbol["005930"]["pit_available_at_ns"] == FETCHED_AT_NS
    assert by_symbol["035720"]["pit_available_at_ns"] == FETCHED_AT_NS + 1
    for row in report.rows:
        assert row["pit_available_at_ns"] > row["ts_ns"]


def test_fractional_prices_keep_their_scale(provider) -> None:
    report = provider.normalize_report(
        batch(
            [
                krx_row(
                    "900110",
                    TDD_OPNPRC="1,234.50",
                    TDD_HGPRC="1,240.00",
                    TDD_LWPRC="1,230.25",
                    TDD_CLSPRC="1,238.75",
                )
            ]
        )
    )
    row = report.rows[0]
    # 소수 2자리가 필요한 행 = scale 2, 값은 정수 틱. float 를 거치지 않는다.
    assert row["price_scale"] == 2
    assert (row["open"], row["high"], row["low"], row["close"]) == (
        123_450,
        124_000,
        123_025,
        123_875,
    )


# ── 결손·미거래 ─────────────────────────────────────────────────────────────


def test_missing_turnover_is_degraded_not_zero(provider) -> None:
    report = provider.normalize_report(batch([krx_row("005930", ACC_TRDVAL="")]))
    row = report.rows[0]
    assert row["turnover"] is None
    assert row["quality"] == "DEGRADED"
    assert report.degraded_rows == 1


def test_untraded_symbol_is_excluded_not_written_as_zero(provider) -> None:
    zeros = dict.fromkeys(("TDD_OPNPRC", "TDD_HGPRC", "TDD_LWPRC", "TDD_CLSPRC"), "0")
    report = provider.normalize_report(
        batch([krx_row("005930"), krx_row("900110", ACC_TRDVOL="0", ACC_TRDVAL="0", **zeros)])
    )
    assert [row["instrument_id"] for row in report.rows] == ["005930"]
    assert report.no_trade_symbols == ["900110"]


def test_halted_symbol_with_carried_close_is_no_trade(provider) -> None:
    """KRX 는 거래 없는 날 시가·고가·저가·거래량 0 + 종가 칸에 기준가를 싣는다(2024-08-06 003560 실측)."""
    carried = dict.fromkeys(("TDD_OPNPRC", "TDD_HGPRC", "TDD_LWPRC"), "0")
    report = provider.normalize_report(
        batch([krx_row("005930"), krx_row("003560", ACC_TRDVOL="0", ACC_TRDVAL="0", **carried)])
    )
    assert [row["instrument_id"] for row in report.rows] == ["005930"]
    assert report.no_trade_symbols == ["003560"]


def test_off_session_only_volume_with_carried_close_is_no_regular_bar(provider) -> None:
    """정규장 체결 없이 시간외 거래량만 있는 날(2025-03-21 145210 실측)도 정규장 봉이 아니다."""
    carried = dict.fromkeys(("TDD_OPNPRC", "TDD_HGPRC", "TDD_LWPRC"), "0")
    report = provider.normalize_report(batch([krx_row("145210", ACC_TRDVOL="1015", **carried)]))
    assert report.rows == []
    assert report.no_trade_symbols == ["145210"]


def test_other_partial_zero_prices_stay_corrupt(provider) -> None:
    with pytest.raises(NormalizeError, match="145210"):
        provider.normalize_report(batch([krx_row("145210", TDD_HGPRC="0")]))


def test_zero_price_with_volume_is_a_corrupt_row(provider) -> None:
    zeros = dict.fromkeys(("TDD_OPNPRC", "TDD_HGPRC", "TDD_LWPRC", "TDD_CLSPRC"), "0")
    with pytest.raises(NormalizeError, match="900110"):
        provider.normalize_report(batch([krx_row("900110", ACC_TRDVOL="1,000", **zeros)]))


def test_missing_price_is_refused(provider) -> None:
    with pytest.raises(NormalizeError, match="TDD_CLSPRC"):
        provider.normalize_report(batch([krx_row("005930", TDD_CLSPRC="")]))


def test_non_numeric_volume_is_refused(provider) -> None:
    with pytest.raises(NormalizeError, match="ACC_TRDVOL"):
        provider.normalize_report(batch([krx_row("005930", ACC_TRDVOL="N/A")]))


# ── 거래일·중복·필터 ────────────────────────────────────────────────────────


def test_row_from_another_trading_date_is_refused(provider) -> None:
    with pytest.raises(NormalizeError, match="20260918"):
        provider.normalize_report(batch([krx_row("005930", BAS_DD="20260918")]))


def test_duplicate_symbol_is_refused(provider) -> None:
    with pytest.raises(NormalizeError, match="두 번"):
        provider.normalize_report(batch([krx_row("005930")], [krx_row("005930")]))


def test_symbol_filter_keeps_only_the_requested_instruments(provider) -> None:
    report = provider.normalize_report(
        batch(
            [krx_row("005930"), krx_row("000660")],
            [krx_row("035720")],
            symbols=("035720",),
        )
    )
    assert [row["instrument_id"] for row in report.rows] == ["035720"]


def test_rows_are_ordered_deterministically(provider) -> None:
    forward = provider.normalize_report(batch([krx_row("005930"), krx_row("000660")]))
    reverse = provider.normalize_report(batch([krx_row("000660"), krx_row("005930")]))
    assert _keys(forward.rows) == _keys(reverse.rows)


def _keys(rows: list[dict[str, Any]]) -> list[str]:
    return [str(row["instrument_id"]) for row in rows]


# ── 기간 파티션 병합 (S8 E-5a) ──────────────────────────────────────────────
#
# `D1` 파티션은 한 달이고 lake 세대는 델타가 아니라 스냅샷이다. 같은 달의 둘째 날을 커밋할 때
# 이번 행만 쓰면 첫째 날이 사라지므로, `merge_with_committed` 가 기존 세대와 합친다.


def committed_bar(symbol: str, *, ts_ns: int = EXPECTED_TS_NS, **overrides: Any) -> dict[str, Any]:
    """커밋돼 있는 bars 한 행(= `stockcore.lake_read_bars` 가 돌려주는 모양)."""
    row: dict[str, Any] = {
        "instrument_id": symbol,
        "market": "KR",
        "ts_ns": ts_ns,
        "open": 71_000,
        "high": 72_000,
        "low": 70_500,
        "close": 71_500,
        "price_scale": 0,
        "volume": 12_345,
        "turnover": 880_000_000,
        "pit_available_at_ns": FETCHED_AT_NS,
        "quality": "HEALTHY",
        "source_id": "krx_openapi",
        "revision": 0,
    }
    row.update(overrides)
    return row


def test_merge_of_a_new_trading_day_keeps_every_committed_row() -> None:
    day_one = [committed_bar("005930"), committed_bar("000660")]
    day_two = [
        committed_bar("005930", ts_ns=EXPECTED_TS_NS + 86_400 * 10**9, pit_available_at_ns=1),
        committed_bar("000660", ts_ns=EXPECTED_TS_NS + 86_400 * 10**9, pit_available_at_ns=1),
    ]
    merged = merge_with_committed(day_one, day_two)

    assert merged.added_rows == 2
    assert merged.carried_pit_rows == 0
    assert len(merged.rows) == 4
    for row in day_one:
        assert row in merged.rows, "커밋된 행은 글자 하나 바뀌지 않는다"
    # 정렬은 (instrument_id, ts_ns, revision) — 커밋 바이트가 수집 순서에 흔들리지 않는다.
    assert [(r["instrument_id"], r["ts_ns"]) for r in merged.rows] == sorted(
        (r["instrument_id"], r["ts_ns"]) for r in day_one + day_two
    )


def test_merge_of_the_same_day_carries_the_first_observation_time() -> None:
    committed = [committed_bar("005930")]
    # 같은 봉을 다시 받아왔다. 수신 시각만 다르다.
    again = [committed_bar("005930", pit_available_at_ns=FETCHED_AT_NS + 10**12)]
    merged = merge_with_committed(committed, again)

    assert (merged.added_rows, merged.carried_pit_rows) == (0, 1)
    assert merged.rows == committed, "재수집이 available_at 을 미래로 밀지 않는다"


def test_a_same_source_correction_is_the_next_revision_not_an_overwrite() -> None:
    """GPT B-0018 P0-1 · IMP-50 §9. r0 은 그대로, r1 이 정정의 수신 시각으로 붙는다."""
    committed = [committed_bar("005930")]
    corrected = [committed_bar("005930", close=71_600, pit_available_at_ns=FETCHED_AT_NS + 1)]
    merged = merge_with_committed(committed, corrected)

    assert (merged.added_rows, merged.carried_pit_rows) == (1, 0)
    assert merged.rows[0] == committed[0], "커밋된 r0 은 글자 하나 바뀌지 않는다"
    assert merged.rows[1] == {**corrected[0], "revision": 1}
    (note,) = merged.revised
    assert "r0 → r1" in note and "close: 71500 → 71600" in note

    # 정정의 정정 = r2 — 최신 revision 과 비교한다.
    again = [committed_bar("005930", close=71_700, pit_available_at_ns=FETCHED_AT_NS + 2)]
    assert [r["revision"] for r in merge_with_committed(merged.rows, again).rows] == [0, 1, 2]
    # 같은 값을 다른 scale 로 적어도 같은 값이다(정정이 아니다).
    rescaled = [committed_bar("005930", open=710_000, high=720_000, low=705_000, close=715_000,
                              turnover=8_800_000_000, price_scale=1)]
    assert merge_with_committed(committed, rescaled).added_rows == 0


def test_a_correction_not_received_later_or_from_another_source_is_a_conflict() -> None:
    committed = [committed_bar("005930")]
    same_instant = [committed_bar("005930", close=71_600)]
    with pytest.raises(BarConflictError, match="수신 시각"):
        merge_with_committed(committed, same_instant)

    other_source = [
        committed_bar("005930", close=71_600, source_id="other", pit_available_at_ns=FETCHED_AT_NS + 1)
    ]
    with pytest.raises(BarConflictError) as caught:
        merge_with_committed(committed, other_source)
    message = str(caught.value)
    assert "close" in message and "71500" in message and "71600" in message
    assert "krx_openapi" in message and "other" in message


def test_the_same_key_twice_in_one_collection_is_refused() -> None:
    rows = [committed_bar("005930"), committed_bar("005930")]
    with pytest.raises(BarConflictError, match="두 번"):
        merge_with_committed([], rows)


def test_a_row_that_is_not_the_bars_contract_is_refused_before_any_merge() -> None:
    broken = committed_bar("005930")
    del broken["turnover"]
    with pytest.raises(NormalizeError, match="turnover"):
        merge_with_committed([], [broken])
