"""macro_reaction_collector — 발표 후 교차자산 반응 관측의 측정 계약.

급소: ①발표를 걸친 진행봉을 기준선으로 쓰는 lookahead ②결손 축의 0 강등 ③보존창 밖 이벤트의
영원한 재시도 ④일시 실패의 반쪽 캡처.  전부 여기서 잠근다.
"""
from __future__ import annotations

from datetime import UTC, datetime

from stockbot.markets.us.sources.macro_reaction_collector import (
    HISTORY_LIMIT_DAYS,
    REACTION_AXES,
    MacroReactionConfig,
    collect_macro_reactions,
    compute_reaction_points,
    parse_binance_klines,
    parse_yahoo_chart_closes,
)

_RELEASE = "2026-08-12T12:30:00Z"
_RELEASE_EPOCH = int(datetime(2026, 8, 12, 12, 30, tzinfo=UTC).timestamp())
_NOW = datetime(2026, 8, 12, 14, 0, tzinfo=UTC)


def _bars(*pairs: tuple[int, float]) -> list[tuple[int, float]]:
    return [(int(ts), float(close)) for ts, close in pairs]


def test_baseline_is_the_last_completed_pre_release_bar_not_the_spanning_bar() -> None:
    # 12:25 봉(12:25~12:30)은 발표 시각에 막 완결 — 기준선 자격 있음.
    # 12:30 봉(12:30~12:35)은 발표를 포함한 진행봉 — 기준선이 되면 lookahead.
    bars = _bars(
        (_RELEASE_EPOCH - 600, 100.0),   # 12:20~12:25
        (_RELEASE_EPOCH - 300, 101.0),   # 12:25~12:30 → 기준선
        (_RELEASE_EPOCH, 103.0),         # 12:30~12:35 → +5분 창
        (_RELEASE_EPOCH + 1500, 102.0),  # 12:55~13:00 → +30분 창
    )
    out = compute_reaction_points(bars, _RELEASE_EPOCH)
    assert out is not None
    assert out["baseline_close"] == 101.0
    assert out["points"]["5"] == round((103.0 / 101.0 - 1) * 100, 4)
    assert out["points"]["30"] == round((102.0 / 101.0 - 1) * 100, 4)


def test_missing_window_bar_stays_none_instead_of_borrowing_a_neighbour() -> None:
    bars = _bars((_RELEASE_EPOCH - 300, 101.0), (_RELEASE_EPOCH, 103.0))
    out = compute_reaction_points(bars, _RELEASE_EPOCH)
    assert out is not None
    # +30분 지평을 **커버하는 봉**(12:55~13:00)이 없으면 이른 봉을 빌리지 않고 None 이다 —
    # +5분 값이 +30분 라벨로 발행되던 창 빌림(감사 A1)의 회귀 락.
    assert out["points"]["5"] == round((103.0 / 101.0 - 1) * 100, 4)
    assert out["points"]["30"] is None
    assert out["point_bar_end_epochs"]["5"] == _RELEASE_EPOCH + 300
    assert out["point_bar_end_epochs"]["30"] is None
    out2 = compute_reaction_points(_bars((_RELEASE_EPOCH - 300, 101.0)), _RELEASE_EPOCH)
    assert out2 is not None and out2["points"]["5"] is None and out2["points"]["30"] is None


def test_no_pre_release_bar_returns_none() -> None:
    assert compute_reaction_points(_bars((_RELEASE_EPOCH, 103.0)), _RELEASE_EPOCH) is None


def test_nonfinite_computed_return_stays_missing() -> None:
    out = compute_reaction_points(_bars((_RELEASE_EPOCH - 300, 1e-300),
        (_RELEASE_EPOCH, 1e300)), _RELEASE_EPOCH)
    assert out is not None
    assert out["points"]["5"] is None and out["point_closes"]["5"] == 1e300


def _yahoo_payload(bars: list[tuple[int, float]]) -> dict:
    return {"chart": {"result": [{
        "timestamp": [ts for ts, _ in bars],
        "indicators": {"quote": [{"close": [close for _, close in bars]}]},
    }], "error": None}}


def _binance_payload(bars: list[tuple[int, float]]) -> list[list[object]]:
    return [[ts * 1000, "0", "0", "0", str(close), "0", (ts + 300) * 1000] for ts, close in bars]


def _event(event_id: str = "US:BLS:CPI:2026-08-12", released: str = _RELEASE) -> dict:
    return {"event_id": event_id, "released_at_utc": released, "actual": 0.2}


def _fetch_for(bars_by_host: dict[str, object]):
    calls: list[str] = []

    def fetch(url: str) -> object:
        calls.append(url)
        for token, payload in bars_by_host.items():
            if token in url:
                if isinstance(payload, Exception):
                    raise payload
                return payload
        raise AssertionError(f"unexpected url {url}")

    fetch.calls = calls  # type: ignore[attr-defined]
    return fetch


def _happy_fetch():
    bars = _bars(
        (_RELEASE_EPOCH - 300, 100.0), (_RELEASE_EPOCH, 101.0), (_RELEASE_EPOCH + 1500, 99.0)
    )
    return _fetch_for({
        "query1.finance.yahoo.com": _yahoo_payload(bars),
        "fapi.binance.com": _binance_payload(bars),
    })


def test_invalid_computed_returns_preserve_prices_and_do_not_claim_window_bars_are_missing():
    bars = _bars((_RELEASE_EPOCH - 300, 1e-300), (_RELEASE_EPOCH, 1e300),
        (_RELEASE_EPOCH + 1500, 1e300))
    fetch = _fetch_for({"query1.finance.yahoo.com": _yahoo_payload(bars),
        "fapi.binance.com": _binance_payload(bars)})
    rows, _receipts = collect_macro_reactions([_event()], _NOW, MacroReactionConfig(fetch_json=fetch))
    row = rows[0]
    assert row["reaction_quality"] == "T30M_MEASUREMENT_INVALID" and row["reactions"] == {}
    assert row["reaction_baselines"]["NQ"]["point_closes"]["30"] == 1e300
    assert "유효성" in row["reaction_gaps"]["NQ"] and "봉 없음" not in row["reaction_gaps"]["NQ"]


def test_collect_observes_all_axes_and_inverts_the_us2y_proxy_sign() -> None:
    rows, receipts = collect_macro_reactions(
        [_event()], _NOW, MacroReactionConfig(fetch_json=_happy_fetch())
    )
    assert len(rows) == 1
    row = rows[0]
    pct_30 = round((99.0 / 100.0 - 1) * 100, 4)
    assert row["reaction_quality"] == "T30M_OBSERVED"
    assert row["reactions"]["NQ"] == pct_30
    assert row["reactions"]["BTC"] == pct_30
    assert row["reactions"]["DXY"] == pct_30
    # US2Y = ZT=F 가격 %변화 부호반전(수익률 방향 프록시) — 가격 하락은 수익률 상승으로 읽는다.
    assert row["reactions"]["US2Y"] == round(-pct_30, 4)
    assert row["reaction_timeline"]["NQ"]["5"] == round((101.0 / 100.0 - 1) * 100, 4)
    # 측정 재현 근거(감사 A3): 기준봉·창 봉의 좌표가 값과 함께 저장된다.
    assert row["reaction_baselines"]["NQ"]["baseline_close"] == 100.0
    assert row["reaction_baselines"]["NQ"]["baseline_bar_end_epoch"] == _RELEASE_EPOCH
    assert row["reaction_baselines"]["NQ"]["point_bar_end_epochs"]["30"] == _RELEASE_EPOCH + 1800
    assert all(receipt["source_type"] == "DERIVED" for receipt in receipts)
    assert all(len(receipt["raw_sha256"]) == 64 for receipt in receipts)
    rate = row["reaction_baselines"]["US2Y"]
    assert rate["point_closes"]["30"] == 99.
    assert rate["measurement"]["unit"] == "PERCENT"
    assert rate["measurement"]["measurement_kind"] == "SIGNED_PRICE_RETURN_PROXY"
    assert rate["measurement"]["sign_multiplier"] == -1
    assert len(rate["raw_sha256"]) == 64


def test_all_axes_empty_payload_is_a_transient_skip_not_a_terminal_capture() -> None:
    """정상 200 빈 페이로드(레이트리밋 형태)가 영구 '봉 없음' 캡처로 박제되던 경로(감사 A2)."""
    fetch = _fetch_for({
        "query1.finance.yahoo.com": {"chart": {"result": [{}], "error": None}},
        "fapi.binance.com": [],
    })
    rows, receipts = collect_macro_reactions(
        [_event()], _NOW, MacroReactionConfig(fetch_json=fetch)
    )
    assert rows == []   # 캡처 없음 → 다음 사이클 재시도
    assert receipts and receipts[0]["status"] == "ERROR"
    assert receipts[0]["error_type"] == "ALL_AXES_EMPTY_PAYLOAD"


def test_window_not_yet_elapsed_is_not_selected() -> None:
    fetch = _happy_fetch()
    rows, receipts = collect_macro_reactions(
        [_event()],
        datetime(2026, 8, 12, 12, 45, tzinfo=UTC),  # 발표 +15분 — 확인 창(+30분+마진) 미경과
        MacroReactionConfig(fetch_json=fetch),
    )
    assert rows == [] and receipts == [] and fetch.calls == []


def test_history_expired_event_is_terminally_marked_instead_of_retrying_forever() -> None:
    fetch = _happy_fetch()
    now = datetime(2026, 11, 1, tzinfo=UTC)
    assert (now - datetime(2026, 8, 12, 12, 30, tzinfo=UTC)).days > HISTORY_LIMIT_DAYS
    rows, receipts = collect_macro_reactions(
        [_event()], now, MacroReactionConfig(fetch_json=fetch)
    )
    assert fetch.calls == []  # 네트워크 0 — 구조적 결손은 조회 없이 판정된다
    assert rows[0]["reaction_quality"] == "UNAVAILABLE_HISTORY"
    assert rows[0]["reactions"] == {}
    assert set(rows[0]["reaction_gaps"]) == {axis for axis, *_ in REACTION_AXES}
    assert receipts[0]["source_type"] == "DERIVED"


def test_transient_axis_failure_skips_the_whole_event_this_cycle() -> None:
    bars = _bars(
        (_RELEASE_EPOCH - 300, 100.0), (_RELEASE_EPOCH, 101.0), (_RELEASE_EPOCH + 1500, 99.0)
    )
    fetch = _fetch_for({
        "query1.finance.yahoo.com": _yahoo_payload(bars),
        "fapi.binance.com": RuntimeError("HTTP 502"),
    })
    rows, receipts = collect_macro_reactions(
        [_event()], _NOW, MacroReactionConfig(fetch_json=fetch)
    )
    # 반쪽 캡처 금지: 축 하나라도 일시 실패면 이번 사이클에는 아무 것도 저장하지 않는다.
    assert rows == []
    assert receipts and receipts[0]["status"] == "ERROR"
    assert receipts[0]["event_id_skipped"] == "US:BLS:CPI:2026-08-12"


def test_already_captured_and_actual_less_events_are_not_selected() -> None:
    fetch = _happy_fetch()
    rows, _receipts = collect_macro_reactions(
        [
            {**_event(), "reaction_captured_at_utc": "2026-08-12T13:30:00Z"},
            {"event_id": "US:BLS:PPI:2026-08-13", "released_at_utc": _RELEASE},  # actual 없음
        ],
        _NOW,
        MacroReactionConfig(fetch_json=fetch),
    )
    assert rows == [] and fetch.calls == []


def test_per_cycle_cap_bounds_public_endpoint_calls() -> None:
    fetch = _happy_fetch()
    events = [
        _event(event_id=f"US:BLS:CPI:2026-08-{day:02d}") for day in range(1, 6)
    ]
    rows, _receipts = collect_macro_reactions(
        events, _NOW, MacroReactionConfig(fetch_json=fetch, max_events_per_cycle=2)
    )
    assert len(rows) == 2
    assert len(fetch.calls) == 2 * len(REACTION_AXES)


def test_parsers_reject_malformed_payloads_loudly() -> None:
    try:
        parse_yahoo_chart_closes({"chart": {"result": None, "error": {"code": "Not Found"}}})
        raise AssertionError("malformed yahoo payload must raise")
    except ValueError:
        pass
    try:
        parse_binance_klines({"code": -1121})
        raise AssertionError("malformed binance payload must raise")
    except ValueError:
        pass
    # 결측 종가는 조용히 건너뛴다(행 전체를 죽이지 않는다).
    payload = _yahoo_payload(_bars((_RELEASE_EPOCH, 1.0)))
    payload["chart"]["result"][0]["indicators"]["quote"][0]["close"] = [None]
    assert parse_yahoo_chart_closes(payload) == []
