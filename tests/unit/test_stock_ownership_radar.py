from __future__ import annotations

from trade.observe.providers.stock_ownership_radar import build_stock_ownership_radar


def test_registered_stock_radar_never_places_crypto_in_stock_brief() -> None:
    out = build_stock_ownership_radar(
        [{"symbol": "005930", "name": "삼성전자"}],
        dart=[{"symbol": "005930", "event_type": "DART_5PCT", "filed_date": "2026-08-20"}],
        sec=[],
        derivative={"rows": [
            {"symbol": "005930", "linked_asset": "xyz:SMSN", "source_type": "HL_HIP3_PERP"},
            {"symbol": "BTC", "linked_asset": "BTC", "source_type": "CRYPTO_PERP"},
        ]},
    )

    assert [row["symbol"] for row in out["rows"]] == ["005930"]
    row = out["rows"][0]
    assert row["underlying_events"][0]["event_type"] == "DART_5PCT"
    assert row["underlying_events"][0]["ownership_rights"] is True
    assert row["derivative_proxy"]["linked_asset"] == "xyz:SMSN"
    assert row["derivative_proxy"]["ownership_rights"] is False


def test_provider_failure_is_not_rendered_as_zero_holdings() -> None:
    out = build_stock_ownership_radar(
        [{"symbol": "005930", "name": "삼성전자"}],
        dart=[],
        sec=[],
        derivative={"status": "UNAVAILABLE", "rows": [], "error": "timeout"},
    )

    assert out["status"] == "PARTIAL"
    assert out["rows"][0]["derivative_proxy"] is None
    assert out["rows"][0]["proxy_status"] == "UNAVAILABLE"
    assert out["blank_reason"] is None


def test_row_with_proxy_does_not_repromote_a_degraded_source() -> None:
    out = build_stock_ownership_radar(
        [{"symbol": "005930", "name": "삼성전자"}],
        dart=[],
        sec=[],
        derivative={
            "status": "PARTIAL",
            "source_type": "HL_HIP3_PERP",
            "errors": ["fills:0xabcdef:RuntimeError"],
            "rows": [{"symbol": "005930", "linked_asset": "xyz:SMSN"}],
        },
    )

    row = out["rows"][0]
    assert row["derivative_proxy"] is not None
    # 행에 프록시가 있어도 부분 관측을 OBSERVED 로 되돌리지 않는다.
    assert row["proxy_status"] == "PARTIAL"
    assert out["status"] == "PARTIAL"


def test_registration_failure_is_partial_and_market_identity_is_preserved() -> None:
    out = build_stock_ownership_radar(
        [{"symbol": "AAPL", "name": "Apple", "market": "US"}],
        dart=[],
        sec=[],
        derivative={"status": "NOT_REQUESTED", "rows": []},
        registration_error="US watchlist unreadable",
    )

    assert out["status"] == "PARTIAL"
    assert out["error"] == "US watchlist unreadable"
    assert out["registration_error"] == "US watchlist unreadable"
    assert out["rows"][0]["market"] == "US"
