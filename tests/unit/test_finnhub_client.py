"""Finnhub 클라이언트(us_trade provider·국장 소비) — 파서·fail-soft·미지 심볼 가드.

선정 근거 = us_flow/data_apis.md §0(5종 중 최고 판정 — 뉴스+ETF 지수 우회+무료 60콜/분).
세션 의미론(pc = 직전 완료 세션 종가·장중이면 c 는 진행 중)은 클라이언트가 판정하지 않음을
계약으로 고정 — 라벨링은 소비자(us_market_clock) 소관.
"""
from __future__ import annotations

import pytest

from us_trade.observe.providers.finnhub_client import (
    US_INDEX_PROXIES,
    FinnhubClient,
    parse_news,
    parse_quote,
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
