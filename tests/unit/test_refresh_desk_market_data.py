import importlib
from datetime import UTC, datetime

import pytest
from trade.shared.utils.env_loader import Settings


def _subject():
    try:
        return importlib.import_module("trade.application.refresh_desk_market_data")
    except ModuleNotFoundError:
        pytest.fail("공통 데스크 시장 데이터 refresh 모듈이 아직 없다")


def test_refresh_market_data_calls_all_shared_inputs_with_one_cutoff(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    now = datetime(2026, 8, 6, 0, 10, tzinfo=UTC)
    settings = Settings(
        {"FINNHUB_API_KEY": "fin", "FRED_API_KEY": "fred", "DART_API_KEY": "dart"},
        "test",
    )
    calls: list[tuple] = []

    monkeypatch.setattr(
        subject, "refresh_us_market_brief",
        lambda key, state_dir, **kwargs: calls.append(
            ("us", key, state_dir, kwargs["fred_api_key"], kwargs["now"])
        ),
    )
    monkeypatch.setattr(
        subject, "refresh_kr_earnings_calendar",
        lambda key, symbols, state_dir, **kwargs: calls.append(
            ("kr", key, tuple(symbols), state_dir, kwargs["now"])
        ),
    )
    context_calls: list[datetime] = []

    receipt = subject.refresh_desk_market_data(
        settings,
        state_dir=tmp_path,
        earnings_symbols=["005930", "000660", "005930"],
        now=now,
        market_context_refresh=lambda cutoff: context_calls.append(cutoff),
    )

    assert calls == [
        ("us", "fin", tmp_path, "fred", now),
        ("kr", "dart", ("005930", "000660"), tmp_path, now),
    ]
    assert context_calls == [now]
    assert receipt.attempted == ("us_market_brief", "kr_earnings", "kr_market_context")


def test_refresh_market_data_isolates_one_axis_failure(monkeypatch, tmp_path) -> None:
    subject = _subject()
    settings = Settings({}, "test")
    monkeypatch.setattr(
        subject, "refresh_us_market_brief",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(RuntimeError("US failed")),
    )
    called: list[str] = []
    monkeypatch.setattr(
        subject, "refresh_kr_earnings_calendar",
        lambda *_args, **_kwargs: called.append("kr"),
    )

    receipt = subject.refresh_desk_market_data(
        settings, state_dir=tmp_path, earnings_symbols=[],
    )

    assert called == ["kr"]
    assert receipt.failures == {"us_market_brief": "RuntimeError: US failed"}


def test_completed_index_refresh_builds_market_flow_with_the_same_quote_client(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    settings = Settings({"KRX_OPENAPI_KEY": "krx"}, "test")
    now = datetime(2026, 8, 6, 0, 10, tzinfo=UTC)
    client = object()
    provider = object()
    source_calls: list[tuple[str, str]] = []
    provider_calls: list[dict] = []
    refresh_calls: list[tuple] = []
    subject._context_dates.clear()
    subject._context_sources.clear()

    monkeypatch.setattr(subject, "_latest_completed_anchor", lambda *_args: "20260805")
    monkeypatch.setattr(subject, "build_shared_quote_client_or_none", lambda _s: client)

    def _source(_settings, *, market, **_kwargs):
        return lambda requested: source_calls.append((market, requested))

    monkeypatch.setattr(subject, "build_krx_regime_bar_source", _source)

    def _provider(**kwargs):
        provider_calls.append(kwargs)
        return provider

    monkeypatch.setattr(subject, "build_board_context_provider", _provider)
    monkeypatch.setattr(
        subject,
        "refresh_market_context_cache_fallback",
        lambda state_dir, **kwargs: refresh_calls.append((state_dir, kwargs)),
    )

    subject._refresh_completed_index_context(settings, tmp_path, now)

    assert source_calls == [("KOSPI", "20260806"), ("KOSDAQ", "20260806")]
    assert provider_calls == [{
        "latest_completed_date": "20260805",
        "market": "KR",
        "client": client,
        "state_dir": tmp_path,
    }]
    assert refresh_calls == [(tmp_path, {"now": now, "board_context_provider": provider})]
