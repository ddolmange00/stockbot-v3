import importlib
import json
from datetime import UTC, datetime
from types import SimpleNamespace

import pytest
from trade.shared.utils.env_loader import Settings


def _subject():
    try:
        return importlib.import_module("trade.application.refresh_desk_market_data")
    except ModuleNotFoundError:
        pytest.fail("공통 데스크 시장 데이터 refresh 모듈이 아직 없다")


def _stub_new_axes(monkeypatch, subject) -> None:
    monkeypatch.setattr(subject, "refresh_kr_market_news", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_public_figures", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_open_gap_forecast", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_linked_ideas", lambda *_a, **_k: None)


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
    _stub_new_axes(monkeypatch, subject)

    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_args, **_kwargs: {"status": "OK", "rows": []},
    )
    monkeypatch.setattr(
        subject,
        "refresh_stock_ownership",
        lambda *_args, **_kwargs: None,
    )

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
    assert receipt.attempted == (
        "official_macro", "us_market_brief", "kr_market_news", "kr_earnings", "kr_market_context",
        "stock_ownership",
        "public_figures", "open_gap_forecast", "linked_ideas",
    )


def test_refresh_market_data_isolates_one_axis_failure(monkeypatch, tmp_path) -> None:
    subject = _subject()
    _stub_new_axes(monkeypatch, subject)
    settings = Settings({}, "test")
    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_args, **_kwargs: {"status": "OK", "rows": []},
    )
    monkeypatch.setattr(subject, "refresh_stock_ownership", lambda *_args, **_kwargs: None)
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


def test_new_public_axes_are_isolated_and_health_snapshot_is_redacted(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    _stub_new_axes(monkeypatch, subject)
    settings = Settings({"BEA_API_KEY": "do-not-export"}, "test")
    monkeypatch.setattr(subject, "refresh_us_market_brief", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_kr_earnings_calendar", lambda *_a, **_k: None)
    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_a, **_k: (_ for _ in ()).throw(RuntimeError("bearer top-secret")),
    )
    called: list[str] = []
    monkeypatch.setattr(subject, "refresh_stock_ownership", lambda *_a, **_k: called.append("ownership"))

    receipt = subject.refresh_desk_market_data(
        settings,
        state_dir=tmp_path,
        earnings_symbols=["005930"],
        now=datetime(2026, 8, 21, tzinfo=UTC),
        market_context_refresh=lambda _cutoff: None,
    )

    assert called == ["ownership"]
    assert receipt.attempted == (
        "official_macro", "us_market_brief", "kr_market_news", "kr_earnings", "kr_market_context",
        "stock_ownership",
        "public_figures", "open_gap_forecast", "linked_ideas",
    )
    health = json.loads((tmp_path / "desk_source_health.json").read_text(encoding="utf-8"))
    encoded = json.dumps(health)
    assert "top-secret" not in encoded
    assert "do-not-export" not in encoded
    assert health["sources"]["official_macro"]["status"] == "ERROR"
    assert health["sources"]["official_macro"]["last_success_at"] is None


def test_two_coordinators_do_not_duplicate_source_refreshes(monkeypatch, tmp_path) -> None:
    subject = _subject()
    now = datetime(2026, 8, 21, tzinfo=UTC)
    calls: list[str] = []
    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_a, **_k: calls.append("official") or {"status": "OK", "rows": []},
    )
    monkeypatch.setattr(
        subject,
        "refresh_us_market_brief",
        lambda *_a, **_k: calls.append("us"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_kr_market_news",
        lambda *_a, **_k: calls.append("news"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_kr_earnings_calendar",
        lambda *_a, **_k: calls.append("earnings"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_stock_ownership",
        lambda *_a, **_k: calls.append("ownership"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_public_figures",
        lambda *_a, **_k: calls.append("people"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_open_gap_forecast",
        lambda *_a, **_k: calls.append("forecast"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_linked_ideas",
        lambda *_a, **_k: calls.append("links"),
    )

    kwargs = {
        "state_dir": tmp_path,
        "earnings_symbols": [],
        "now": now,
        "market_context_refresh": lambda _cutoff: calls.append("context"),
    }
    first = subject.refresh_desk_market_data(Settings({}, "test"), **kwargs)
    second = subject.refresh_desk_market_data(Settings({}, "test"), **kwargs)

    assert first.attempted == (
        "official_macro", "us_market_brief", "kr_market_news", "kr_earnings", "kr_market_context",
        "stock_ownership",
        "public_figures", "open_gap_forecast", "linked_ideas",
    )
    assert second.attempted == ()
    assert calls == [
        "official", "us", "news", "earnings", "context", "ownership", "people", "forecast", "links",
    ]


def test_kr_market_news_collects_broad_topics_dedupes_and_preserves_kst_timestamp(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    now = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)

    def _fetch(query, **_kwargs):
        return [SimpleNamespace(
            title=f"<b>{query}</b> 시장 영향 점검",
            url="https://news.example.com/shared" if query != "코스피" else "https://news.example.com/kospi",
            pub_date=datetime(2026, 8, 23, 9, 15, tzinfo=UTC),
        )]

    monkeypatch.setattr(subject, "fetch_naver_news", _fetch)
    result = subject.refresh_kr_market_news(
        Settings({"NAVER_CLIENT_ID": "id", "NAVER_CLIENT_SECRET": "secret"}, "test"),
        tmp_path,
        now=now,
    )

    payload = json.loads((tmp_path / "kr_market_news.json").read_text(encoding="utf-8"))
    assert result == {"status": "OK", "row_count": 2, "last_success_at": now.isoformat()}
    assert payload["schema"] == "kr_market_news.v1"
    assert payload["generated_at_utc"] == now.isoformat()
    assert payload["rows"][0]["published_at"].endswith("+00:00")
    assert "<b>" not in payload["rows"][0]["title"]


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


def test_completed_bar_cursor_advances_after_close_and_on_weekend() -> None:
    subject = _subject()
    from zoneinfo import ZoneInfo

    kst = ZoneInfo("Asia/Seoul")
    assert subject._completed_bar_cursor(
        datetime(2026, 8, 21, 15, 29, tzinfo=kst)
    ) == "20260821"
    assert subject._completed_bar_cursor(
        datetime(2026, 8, 21, 15, 30, tzinfo=kst)
    ) == "20260822"
    assert subject._completed_bar_cursor(
        datetime(2026, 8, 22, 23, 0, tzinfo=kst)
    ) == "20260822"


def test_completed_index_refresh_gate_uses_request_cursor_not_stale_anchor(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    from zoneinfo import ZoneInfo

    settings = Settings({}, "test")
    subject._context_dates.clear()
    subject._context_sources.clear()
    calls: list[str] = []
    monkeypatch.setattr(subject, "build_shared_quote_client_or_none", lambda _s: None)
    monkeypatch.setattr(
        subject,
        "build_krx_regime_bar_source",
        lambda *_a, **_k: (lambda cursor: calls.append(cursor)),
    )
    monkeypatch.setattr(subject, "_latest_completed_anchor", lambda *_a: "20260820")
    monkeypatch.setattr(subject, "build_board_context_provider", lambda **_k: object())
    monkeypatch.setattr(subject, "refresh_market_context_cache_fallback", lambda *_a, **_k: None)
    now = datetime(2026, 8, 21, 15, 31, tzinfo=ZoneInfo("Asia/Seoul"))

    subject._refresh_completed_index_context(settings, tmp_path, now)
    subject._refresh_completed_index_context(settings, tmp_path, now)

    assert calls == ["20260822", "20260822"]
