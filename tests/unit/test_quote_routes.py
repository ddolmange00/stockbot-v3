"""QL 데스크 표면 테스트 — 시세 판독 + "보는 중" 마커 라우트.

경계: 대시보드는 **시세를 직접 받지 않는다**(KIS 무키 표면 불변). 판독은 워커 산출 직독이고,
마커 라우트는 파일 하나만 쓴다.
"""
from __future__ import annotations

import pytest
from fastapi.testclient import TestClient

from stockbot.analysis.quote_poll import poll_once, write_watch_marker
from stockbot.shared.paths import (
    display_extended_chart_path,
    live_chart_bars_path,
    quote_watch_dir,
)
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app
from tests.unit.test_quote_poll import _OPEN, _Client


@pytest.fixture
def env(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    observe_dir = tmp_path / "observe"
    for path in (state_dir, log_dir, observe_dir):
        path.mkdir()
    client = TestClient(create_app(
        state_dir, log_dir, surface_snapshot_path=observe_dir / "surface_snapshot.json",
        observe_dir=observe_dir, inbox_dir=tmp_path / "inbox",
        knowledge_root=tmp_path / "knowledge",
    ))
    return client, state_dir


def test_quotes_route_is_honest_when_the_worker_has_not_polled(env):
    client, _state = env
    body = client.get("/api/quotes").json()
    assert body["ok"] is True
    assert body["quotes"] == {}
    assert "워커" in body["blank_reason"]


def test_quotes_route_projects_the_worker_output_with_age(env):
    client, state = env
    poll_once(state_dir=state, kr_client=_Client(), holdings=["005930"], now=_OPEN)
    body = client.get("/api/quotes").json()
    row = body["quotes"]["KR_005930"]
    assert (row["price"], row["change_pct"], row["currency"]) == (246000.0, 1.44, "KRW")
    assert row["age_sec"] is not None       # 실시간 기준 나이(화면 STALE 판정 입력)
    assert body["session"]["kr_open"] is True


def test_watch_route_writes_one_marker_and_defers_polling(env):
    client, state = env
    response = client.post("/api/quote_watch", json={"symbol": "005930", "market": "KR"})
    body = response.json()
    assert (response.status_code, body["ok"], body["poll"]) == (200, True, "PENDING_WORKER")
    assert len(list(quote_watch_dir(state).glob("*.json"))) == 1
    # 같은 종목 재발행은 파일을 늘리지 않는다(TTL 연장일 뿐).
    client.post("/api/quote_watch", json={"symbol": "005930", "market": "KR"})
    assert len(list(quote_watch_dir(state).glob("*.json"))) == 1


def test_watch_route_rejects_bad_input(env):
    client, state = env
    assert client.post("/api/quote_watch", json={}).status_code == 400
    assert client.post("/api/quote_watch",
                       json={"symbol": "../etc", "market": "KR"}).status_code == 400
    assert not list(quote_watch_dir(state).glob("*.json"))


def test_dashboard_never_fetches_quotes_itself(env):
    """표면은 KIS 를 부르지 않는다 — 값이 생기려면 워커가 폴해야 한다(무키 경계)."""
    client, state = env
    write_watch_marker(state, "005930", "KR")
    assert client.get("/api/quotes").json()["quotes"] == {}


def test_live_chart_route_reads_worker_snapshot_and_filters_exact_identity(env):
    client, state = env
    write_json(live_chart_bars_path(state), {
        "schema_version": "live_chart_bars.v1",
        "generated_at_utc": "2026-08-06T00:31:02+00:00",
        "series": [
            {"market": "KR", "symbol": "005930", "interval": "1m", "freshness": "LIVE",
             "bars": [{"time": "2026-08-06T09:31:00+09:00", "close": 70100}]},
            {"market": "US", "symbol": "AAPL", "interval": "1m", "freshness": "STALE",
             "bars": [{"time": "2026-08-05T09:31:00-04:00", "close": 201.25}]},
        ],
    })
    body = client.get("/api/stock/chart/live?market=US&symbol=AAPL").json()
    assert body["available"] is True and body["series"]["symbol"] == "AAPL"
    assert body["series"]["freshness"] == "STALE"
    assert client.get("/api/stock/chart/live?market=KR&symbol=AAPL").json()["error"] == "SERIES_NOT_FOUND"


def test_live_chart_route_recomputes_frozen_freshness_and_merges_nxt_history(env):
    client, state = env
    observe = state.parent / "observe"
    write_json(live_chart_bars_path(state), {
        "schema_version": "live_chart_bars.v1",
        "generated_at_utc": "2020-01-01T00:00:00+00:00",
        "series": [{
            "market": "KR", "symbol": "439090", "interval": "1m", "freshness": "LIVE",
            "as_of_utc": "2020-01-01T00:00:00+00:00",
            "bars": [{"time": "2020-01-01T15:41:00+09:00", "open": 18100,
                      "high": 18100, "low": 18100, "close": 18100, "volume": 1,
                      "session": "NXT", "complete": False}],
        }],
    })
    write_json(display_extended_chart_path(observe, "KR", "439090"), {
        "schema_version": "display_extended_chart.v1", "market": "KR", "symbol": "439090",
        "interval": "1m", "source": "kis_daily_minute_history_nxt",
        "as_of_utc": "2020-01-01T07:00:00+00:00",
        "bars": [{"time": "2020-01-01T15:40:00+09:00", "open": 18200,
                  "high": 18200, "low": 18000, "close": 18150, "volume": 20,
                  "session": "NXT", "complete": True}],
    })

    row = client.get("/api/stock/chart/live?market=KR&symbol=439090").json()["series"]
    assert row["freshness"] == "STALE"
    assert row["bar_count"] == 2
    assert [bar["time"] for bar in row["bars"]] == [
        "2020-01-01T15:40:00+09:00", "2020-01-01T15:41:00+09:00",
    ]


def test_live_chart_route_is_honest_for_missing_or_corrupt_worker_state(env):
    client, state = env
    missing = client.get("/api/stock/chart/live?market=KR&symbol=005930").json()
    assert missing == {"available": False, "series": None, "error": "LIVE_STATE_MISSING"}
    live_chart_bars_path(state).write_text("{broken", encoding="utf-8")
    broken = client.get("/api/stock/chart/live?market=KR&symbol=005930").json()
    assert broken == {"available": False, "series": None, "error": "LIVE_STATE_UNREADABLE"}
