from __future__ import annotations

import json

from stockbot.market_data.bars.kis_live_chart_stream import (
    heartbeat_reply,
    parse_kis_trade_frame,
    reconnect_delay,
    resolve_live_targets,
    subscription_key,
    subscription_keys,
)


def test_parse_us_trade_frame_uses_exchange_timestamp_and_verified_symbol() -> None:
    # 2026-08-06 실측: 공식 25개 컬럼 앞에 구독키(DNASAAPL)가 붙어 wire row는 26개다.
    fields = [""] * 26
    fields[0] = "DNASAAPL"
    fields[1] = "AAPL"
    fields[4] = "20260805"
    fields[5] = "093142"
    fields[11] = "201.2500"
    fields[19] = "4"
    fields[20] = "1004"
    fields[25] = "1"
    frame = "0|HDFSCNT0|1|" + "^".join(fields)

    ticks, error = parse_kis_trade_frame(frame, expected={"US_AAPL"})
    assert error is None and len(ticks) == 1
    tick = ticks[0]
    assert (tick.market, tick.symbol, tick.price, tick.size, tick.cumulative_volume) == (
        "US", "AAPL", 201.25, 4, 1004,
    )
    assert tick.occurred_at.isoformat() == "2026-08-05T09:31:42-04:00"
    assert tick.session == "REGULAR"

    fields[0] = "DNASMSFT"
    assert parse_kis_trade_frame("0|HDFSCNT0|1|" + "^".join(fields), expected={"US_AAPL"}) == (
        [], "SUBSCRIPTION_KEY_MISMATCH",
    )


def test_parse_kr_trade_frame_uses_business_date_and_rejects_cross_symbol() -> None:
    fields = [""] * 46
    fields[0] = "005930"
    fields[1] = "093142"
    fields[2] = "70100"
    fields[12] = "3"
    fields[13] = "1003"
    fields[33] = "20260806"
    frame = "0|H0STCNT0|1|" + "^".join(fields)

    ticks, error = parse_kis_trade_frame(frame, expected={"KR_005930"})
    assert error is None and ticks[0].occurred_at.isoformat() == "2026-08-06T09:31:42+09:00"
    assert parse_kis_trade_frame(frame, expected={"KR_000660"}) == ([], "IDENTITY_MISMATCH")


def test_malformed_or_unrelated_frames_are_honestly_rejected() -> None:
    assert parse_kis_trade_frame("garbage", expected=set()) == ([], "MALFORMED_FRAME")
    assert parse_kis_trade_frame("0|UNKNOWN|1|x", expected=set()) == ([], "UNSUPPORTED_TR")
    assert parse_kis_trade_frame("0|HDFSCNT0|2|x", expected=set()) == ([], "COUNT_MISMATCH")


def test_pingpong_control_message_is_echoed_but_other_json_is_not() -> None:
    ping = json.dumps({"header": {"tr_id": "PINGPONG"}, "body": {"x": 1}})
    assert heartbeat_reply(ping) == ping
    assert heartbeat_reply(json.dumps({"header": {"tr_id": "HDFSCNT0"}})) is None
    assert heartbeat_reply("not-json") is None


def test_subscription_keys_and_reconnect_backoff_are_bounded() -> None:
    assert subscription_key("KR", "005930", exchange=None) == ("H0STCNT0", "005930")
    assert subscription_key("US", "AAPL", exchange="NAS") == ("HDFSCNT0", "DNASAAPL")
    assert subscription_key("US", "BRK.B", exchange="NYS") == ("HDFSCNT0", "DNYSBRK.B")
    assert [reconnect_delay(i) for i in range(7)] == [1, 2, 4, 8, 16, 30, 30]


def test_us_subscribes_normal_and_day_market_and_kr_subscribes_krx_and_nxt() -> None:
    assert subscription_keys("US", "AAPL", exchange="NAS") == (
        ("HDFSCNT0", "DNASAAPL"), ("HDFSCNT0", "RBAQAAPL"),
    )
    assert subscription_keys("KR", "005930", exchange=None) == (
        ("H0STCNT0", "005930"), ("H0NXCNT0", "005930"),
    )


def test_us_day_and_after_frames_keep_the_provider_session() -> None:
    fields = [""] * 26
    fields[0], fields[1], fields[4], fields[5] = "RBAQAAPL", "AAPL", "20260805", "020000"
    fields[11], fields[19], fields[20], fields[25] = "310", "2", "100", "1"
    ticks, error = parse_kis_trade_frame(
        "0|HDFSCNT0|1|" + "^".join(fields), expected={"US_AAPL"},
    )
    assert error is None and ticks[0].session == "DAY"
    fields[0], fields[5], fields[25] = "DNASAAPL", "180000", "3"
    ticks, error = parse_kis_trade_frame(
        "0|HDFSCNT0|1|" + "^".join(fields), expected={"US_AAPL"},
    )
    assert error is None and ticks[0].session == "AFTER"


def test_active_watch_targets_resolve_us_exchange_without_guessing() -> None:
    watches = [
        {"market": "KR", "symbol": "005930"},
        {"market": "US", "symbol": "AAPL"},
        {"market": "US", "symbol": "UNKNOWN"},
    ]
    targets, skipped = resolve_live_targets(watches, {"AAPL": "NASDAQ"})
    assert {(t.market, t.symbol, t.exchange) for t in targets} == {
        ("KR", "005930", None), ("US", "AAPL", "NAS"),
    }
    assert skipped == ("US_UNKNOWN_EXCHANGE_UNKNOWN",)
