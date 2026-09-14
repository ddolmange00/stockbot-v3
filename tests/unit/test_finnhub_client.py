"""Finnhub 클라이언트(us_trade provider·국장 소비) — 파서·fail-soft·미지 심볼 가드.

선정 근거 = us_flow/data_apis.md §0(5종 중 최고 판정 — 뉴스+ETF 지수 우회+무료 60콜/분).
세션 의미론(pc = 직전 완료 세션 종가·장중이면 c 는 진행 중)은 클라이언트가 판정하지 않음을
계약으로 고정 — 라벨링은 소비자(us_market_clock) 소관.
"""
from __future__ import annotations

import pytest

from stockbot.markets.us.sources.finnhub_client import (
    US_INDEX_PROXIES,
    FinnhubClient,
    parse_basic_financials,
    parse_company_profile,
    parse_news,
    parse_quote,
    parse_recommendation_trends,
)

# Finnhub /quote 실형상(공식 docs 예시 미러 — c/d/dp/h/l/o/pc/t)
_QUOTE_OK = {
    "c": 627.58, "d": 1.23, "dp": 0.1963, "h": 629.86, "l": 624.69,
    "o": 626.02, "pc": 626.35, "t": 1752865200,
}


def test_parse_quote_ok():
    q = parse_quote("SPY", "S&P500(SPY)", _QUOTE_OK)
    assert q is not None
    assert q.current == 627.58 and q.prev_close == 626.35
    assert q.change_pct == pytest.approx(0.1963)
    assert q.ts_epoch == 1752865200
    assert q.label == "S&P500(SPY)"


def test_parse_quote_unknown_symbol_all_zeros_is_none():
    """Finnhub 는 미지 심볼에 전부 0 응답(에러 아님) — c/pc>0 검증이 가드를 겸한다."""
    zeros = {"c": 0, "d": None, "dp": None, "h": 0, "l": 0, "o": 0, "pc": 0, "t": 0}
    assert parse_quote("NOPE", "?", zeros) is None


@pytest.mark.parametrize("bad", [None, [], "x", {"c": "nan", "pc": 1.0, "dp": 0.1},
                                 {"c": 1.0, "pc": float("inf"), "dp": 0.1}])
def test_parse_quote_malformed_is_none(bad):
    assert parse_quote("SPY", "l", bad) is None


def test_parse_news_rows_and_limit():
    payload = [
        {"headline": "Trump comments on tariffs", "source": "AP", "datetime": 1752865200,
         "url": "https://x", "summary": "s"},
        {"headline": "", "source": "AP", "datetime": 1752865201},          # 빈 헤드라인 drop
        {"headline": "Fed holds rates", "source": "R", "datetime": 0},     # ts 0 drop
        "garbage",                                                          # 비-dict drop
        {"headline": "CPI beats", "source": "B", "datetime": 1752865300, "url": "", "summary": ""},
    ]
    items = parse_news(payload, limit=10)
    assert [i.headline for i in items] == ["Trump comments on tariffs", "CPI beats"]
    assert parse_news(payload, limit=1)[0].headline == "Trump comments on tariffs"
    assert parse_news({"not": "a list"}) == []


def test_client_snapshot_partial_success_and_fail_soft():
    """3 프록시 중 1개 fetch 실패 → 나머지 2개 반환(결측 축은 정직 누락·전체 불사)."""
    calls: list[str] = []

    def fake_fetch(path: str, params: dict[str, str]):
        calls.append(params.get("symbol", path))
        if params.get("symbol") == "DIA":
            raise RuntimeError("boom")
        return dict(_QUOTE_OK)

    c = FinnhubClient("k", fetch_fn=fake_fetch)
    out = c.fetch_us_market_snapshot()
    assert [q.symbol for q in out] == ["SPY", "QQQ"]
    assert calls == [s for s, _ in US_INDEX_PROXIES]


def test_client_news_fail_soft_empty():
    def boom(path, params):
        raise RuntimeError("net down")

    assert FinnhubClient("k", fetch_fn=boom).fetch_market_news() == []


def test_client_requires_key():
    with pytest.raises(ValueError):
        FinnhubClient("  ")


def test_proxy_labels_are_honest():
    """QQQ = 나스닥100(나스닥 종합 아님) — 라벨 정직 표기 계약(data_apis.md §1)."""
    labels = dict(US_INDEX_PROXIES)
    assert "나스닥100" in labels["QQQ"]
    assert "종합" not in labels["QQQ"]


# ── SU-2: Basic Financials / Profile2 / Recommendation (실측 형상 미러 · 2026-08-05 probe) ─────

# /stock/metric?metric=all 실응답 축약(AAPL 실측)
_METRIC_OK = {
    "symbol": "AAPL",
    "metric": {
        "peTTM": 35.0428, "peAnnual": 40.3363, "pbAnnual": 50.978, "pb": 50.9,
        "epsTTM": 8.7233, "epsAnnual": 7.465, "marketCapitalization": 4518066.5,
        "52WeekHigh": 344.5699, "52WeekLow": 201.5,
    },
    "series": {"annual": {
        "eps": [{"period": "2025-09-27", "v": 7.465}, {"period": "2024-09-28", "v": 6.0836}],
        "roa": [{"period": "2025-09-27", "v": 0.3118}, {"period": "2024-09-28", "v": 0.2568}],
        "grossMargin": [{"period": "2025-09-27", "v": 0.4691}],
    }},
}


def test_parse_basic_financials_ratios_and_annual_join():
    bf = parse_basic_financials("AAPL", _METRIC_OK)
    assert bf is not None
    assert bf.pe_ttm == pytest.approx(35.0428) and bf.pb_annual == pytest.approx(50.978)
    assert bf.eps_ttm == pytest.approx(8.7233) and bf.eps_annual == pytest.approx(7.465)
    assert bf.market_cap_musd == pytest.approx(4518066.5)  # 백만 달러(raw)
    assert bf.week52_high == pytest.approx(344.5699)
    # series.annual 은 지표별 목록을 period 로 조인 · eps 있는 연도만 · 최신부터
    assert [a.fiscal_year for a in bf.annual] == [2025, 2024]
    assert bf.annual[0].eps == pytest.approx(7.465)
    assert bf.annual[0].roa == pytest.approx(0.3118)
    assert bf.annual[0].gross_margin == pytest.approx(0.4691)
    assert bf.annual[1].gross_margin is None  # 2024 는 grossMargin 미제공 → None(지어내지 않음)


def test_parse_basic_financials_drops_annual_year_without_eps():
    payload = {"symbol": "X", "metric": {},
               "series": {"annual": {"roa": [{"period": "2025-01-01", "v": 0.1}]}}}
    bf = parse_basic_financials("X", payload)
    assert bf is not None and bf.annual == ()  # eps 없는 연도는 스냅샷 근거 부재 → 버림


def test_parse_basic_financials_missing_metric_is_none():
    assert parse_basic_financials("X", {"series": {}}) is None
    assert parse_basic_financials("X", None) is None


def test_parse_company_profile_ok_and_unknown():
    payload = {"name": "Apple Inc", "ticker": "AAPL",
               "exchange": "NASDAQ NMS - GLOBAL MARKET", "finnhubIndustry": "Technology",
               "marketCapitalization": 4527551.1, "weburl": "https://www.apple.com/",
               "ipo": "1980-12-12", "country": "US", "currency": "USD",
               "shareOutstanding": 14687.36}
    p = parse_company_profile("AAPL", payload)
    assert p is not None and p.name == "Apple Inc" and p.industry == "Technology"
    assert p.share_outstanding == pytest.approx(14687.36)
    assert parse_company_profile("NOPE", {}) is None  # 미지 심볼 = 빈 dict → None


def test_parse_recommendation_trends_counts_and_order():
    payload = [
        {"symbol": "AAPL", "period": "2026-06-01", "strongBuy": 14, "buy": 24,
         "hold": 15, "sell": 2, "strongSell": 0},
        {"symbol": "AAPL", "period": "2026-08-01", "strongBuy": 13, "buy": 24,
         "hold": 14, "sell": 3, "strongSell": 0},
        "garbage",
        {"symbol": "AAPL", "period": "bad"},  # period 형식 불량 drop
    ]
    rows = parse_recommendation_trends(payload)
    assert [r.period for r in rows] == ["2026-08-01", "2026-06-01"]  # NEWEST-FIRST
    assert rows[0].strong_buy == 13 and rows[0].hold == 14
    assert parse_recommendation_trends({"not": "list"}) == []


def test_client_new_axes_fail_soft():
    """새 4축(재무·프로필·종목뉴스·의견)은 fetch 실패 시 None/[](브리핑/분석 불사)."""
    def boom(path, params):
        raise RuntimeError("net down")

    c = FinnhubClient("k", fetch_fn=boom)
    assert c.fetch_basic_financials("AAPL") is None
    assert c.fetch_company_profile("AAPL") is None
    assert c.fetch_company_news("AAPL", from_date="2026-07-01", to_date="2026-08-01") == []
    assert c.fetch_recommendation_trends("AAPL") == []


def test_client_company_news_reuses_news_parser():
    def fake(path, params):
        assert path == "/company-news"
        assert params["symbol"] == "AAPL"
        return [{"headline": "Apple earnings beat", "source": "R",
                 "datetime": 1785884880, "url": "https://x", "summary": "s"}]

    items = FinnhubClient("k", fetch_fn=fake).fetch_company_news(
        "AAPL", from_date="2026-07-01", to_date="2026-08-01"
    )
    assert [i.headline for i in items] == ["Apple earnings beat"]


def test_client_earnings_calendar_filters_at_source_by_symbol():
    def fake(path, params):
        assert path == "/calendar/earnings"
        assert params == {
            "from": "2026-08-13", "to": "2026-12-11", "symbol": "AAPL",
        }
        return {"earningsCalendar": [{
            "date": "2026-10-28", "symbol": "AAPL", "hour": "amc",
            "quarter": 4, "year": 2026,
            "epsEstimate": 2.019, "revenueEstimate": 115_064_400_597,
            "epsActual": 999,  # whitelist 밖 실제값은 미래 이벤트 계약에 섞지 않는다.
        }]}

    rows = FinnhubClient("k", fetch_fn=fake).fetch_earnings_calendar(
        from_date="2026-08-13", to_date="2026-12-11", symbol="aapl",
    )

    assert rows == [{
        "date": "2026-10-28", "symbol": "AAPL", "hour": "amc",
        "quarter": 4, "year": 2026,
        "eps_estimate": 2.019, "revenue_estimate": 115_064_400_597.0,
    }]


def test_client_earnings_calendar_strict_mode_preserves_provider_failure():
    def boom(path, params):
        raise RuntimeError("transport down")

    client = FinnhubClient("k", fetch_fn=boom)
    assert client.fetch_earnings_calendar(
        from_date="2026-08-13", to_date="2026-12-11",
    ) == []
    with pytest.raises(RuntimeError, match="transport down"):
        client.fetch_earnings_calendar(
            from_date="2026-08-13", to_date="2026-12-11",
            raise_on_error=True,
        )

    malformed = FinnhubClient(
        "k", fetch_fn=lambda path, params: {"earningsCalendar": [
            {"date": "", "symbol": "AAPL"},
            {"date": "2026-08-20"},
            "oops",
        ]},
    )
    with pytest.raises(ValueError, match="3 malformed rows"):
        malformed.fetch_earnings_calendar(
            from_date="2026-08-13", to_date="2026-12-11",
            raise_on_error=True,
        )


def test_client_earnings_history_keeps_actuals_and_announcement_date():
    client = FinnhubClient("k", fetch_fn=lambda path, params: {"earningsCalendar": [{
        "date": "2026-07-31", "symbol": "AAPL", "hour": "amc", "quarter": 3,
        "year": 2026, "epsActual": 1.57, "epsEstimate": 1.43,
        "revenueActual": 94_000_000_000, "revenueEstimate": 89_000_000_000,
    }]})
    rows = client.fetch_earnings_history(
        symbol="AAPL", from_date="2025-01-01", to_date="2026-08-12",
        raise_on_error=True,
    )
    assert rows[0]["date"] == "2026-07-31"
    assert rows[0]["eps_actual"] == 1.57
    assert rows[0]["revenue_estimate"] == 89_000_000_000.0


def test_client_company_earnings_keeps_exact_fiscal_identity() -> None:
    def fake(path, params):
        assert path == "/stock/earnings"
        assert params == {"symbol": "BRZE", "limit": 12}
        return [{
            "symbol": "BRZE", "period": "2025-09-30", "quarter": 2, "year": 2026,
            "actual": 0.15, "estimate": 0.0305,
            "surprise": 0.1195, "surprisePercent": 391.8033,
        }]

    rows = FinnhubClient("k", fetch_fn=fake).fetch_company_earnings(
        symbol="brze", raise_on_error=True,
    )

    assert rows == [{
        "symbol": "BRZE", "period": "2025-09-30", "quarter": 2, "year": 2026,
        "eps_actual": 0.15, "eps_estimate": 0.0305,
        "surprise": 0.1195, "surprise_pct": 391.8033,
    }]


def test_client_company_earnings_strictly_rejects_cross_symbol_rows() -> None:
    client = FinnhubClient("k", fetch_fn=lambda path, params: [{
        "symbol": "OTHER", "period": "2025-09-30", "quarter": 2, "year": 2026,
        "actual": 1.0,
    }])

    with pytest.raises(ValueError, match="1 malformed row"):
        client.fetch_company_earnings(symbol="BRZE", raise_on_error=True)
