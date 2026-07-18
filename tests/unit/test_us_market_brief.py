"""us_market_brief(전일 미국장 일 캐시) + surface_export us_market 투영 + DevStatusReader 테스트."""
from __future__ import annotations

import json
from datetime import UTC, datetime

from us_trade.observe.us_market_brief import US_MARKET_BRIEF_FILENAME, refresh_us_market_brief

_NOW = datetime(2026, 7, 19, 1, 0, tzinfo=UTC)  # KST 10:00


def _fetch_stub(calls: list):
    def fetch(path: str, params: dict) -> object:
        calls.append(path)
        if path == "/quote":
            return {"c": 560.0, "pc": 550.0, "dp": 1.82, "o": 552.0, "h": 561.0, "l": 551.0, "t": 1789000000}
        return [{"headline": "Fed holds rates", "source": "Reuters", "datetime": 1789000000, "id": 1}]
    return fetch


def _patched_client(monkeypatch, calls):
    from us_trade.observe.providers import finnhub_client as fc
    monkeypatch.setattr(fc, "_default_fetch", lambda key: _fetch_stub(calls))


def test_refresh_fetches_once_per_kst_day(tmp_path, monkeypatch):
    calls: list = []
    _patched_client(monkeypatch, calls)
    b1 = refresh_us_market_brief("k", tmp_path, now=_NOW)
    assert b1 is not None and b1["kst_date"] == "2026-07-19"
    assert len(b1["quotes"]) == 3 and b1["news"][0]["headline"] == "Fed holds rates"
    n_first = len(calls)
    assert n_first == 4  # quote 3 + news 1
    # 같은 날 재호출 = fetch 0(캐시 직독)
    b2 = refresh_us_market_brief("k", tmp_path, now=_NOW)
    assert len(calls) == n_first and b2["kst_date"] == "2026-07-19"
    # 파일 영속 확인
    disk = json.loads((tmp_path / US_MARKET_BRIEF_FILENAME).read_text())
    assert disk["kst_date"] == "2026-07-19"


def test_refresh_key_absent_returns_cache_or_none(tmp_path, monkeypatch):
    calls: list = []
    _patched_client(monkeypatch, calls)
    assert refresh_us_market_brief(None, tmp_path, now=_NOW) is None  # 캐시 無 + 키 無
    refresh_us_market_brief("k", tmp_path, now=_NOW)  # 캐시 생성
    # 다음 날 키가 사라져도 구 캐시 반환(asof 로 정직 표기 — 빈 화면보다 어제 브리핑)
    nxt = datetime(2026, 7, 20, 1, 0, tzinfo=UTC)
    got = refresh_us_market_brief(None, tmp_path, now=nxt)
    assert got is not None and got["kst_date"] == "2026-07-19"


def test_refresh_total_failure_keeps_old_cache(tmp_path, monkeypatch):
    calls: list = []
    _patched_client(monkeypatch, calls)
    refresh_us_market_brief("k", tmp_path, now=_NOW)
    # 전량 실패 fetch 로 교체 후 다음 날 → 구 캐시 유지(어제 데이터 오버라이트 금지)
    from us_trade.observe.providers import finnhub_client as fc
    def _boom(key):
        def fetch(path, params):
            raise RuntimeError("finnhub down")
        return fetch
    monkeypatch.setattr(fc, "_default_fetch", _boom)
    nxt = datetime(2026, 7, 20, 1, 0, tzinfo=UTC)
    got = refresh_us_market_brief("k", tmp_path, now=nxt)
    assert got is not None and got["kst_date"] == "2026-07-19"


def test_surface_export_projects_us_market(tmp_path):
    from trade.infra import surface_export
    (tmp_path / US_MARKET_BRIEF_FILENAME).write_text(json.dumps({
        "kst_date": "2026-07-19", "fetched_at_utc": "2026-07-19T01:00:00+00:00",
        "quotes": [{"symbol": "SPY", "label": "S&P500(SPY)", "current": 560.0,
                    "prev_close": 550.0, "change_pct": 1.82, "extra": "DROP"}],
        "news": [{"headline": "Fed holds rates", "source": "Reuters", "ts_epoch": 1789000000}],
    }))
    sec = surface_export._read_us_market(tmp_path)
    assert sec["quotes"][0]["change_pct"] == 1.82
    assert sec["news"][0]["headline"] == "Fed holds rates"
    assert sec["kst_date"] == "2026-07-19" and sec["blank_reason"] is None
    assert "extra" not in json.dumps(sec)  # 화이트리스트 외 드롭


def test_surface_export_us_market_absent_is_honest_blank(tmp_path):
    from trade.infra import surface_export
    sec = surface_export._read_us_market(tmp_path)
    assert sec["quotes"] == [] and sec["news"] == [] and sec["blank_reason"]


# ── DevStatusReader ────────────────────────────────────────────────────────────
def test_dev_reader_status_and_tail(tmp_path):
    from dashboard.dev_reader import DevStatusReader
    (tmp_path / ".run").mkdir()
    (tmp_path / "logs").mkdir()
    (tmp_path / ".run" / "trade_runner.pid").write_text("999999999")  # 존재하지 않는 PID
    (tmp_path / "logs" / "trade_runner.log").write_text(
        "\n".join(f"line-{i}" for i in range(300)) + "\nappkey=SECRETVALUE123\n"
    )
    r = DevStatusReader(tmp_path)
    st = r.status()
    row = next(p for p in st["processes"] if p["name"] == "trade_runner")
    assert row["pid"] == 999999999 and row["alive"] is False  # 죽은 PID = 정직 정지 표시
    tail = r.log_tail("trade_runner", 100)
    assert tail["error"] is None and len(tail["lines"]) == 100
    assert tail["lines"][-1].startswith("appkey=") and "SECRETVALUE123" not in tail["lines"][-1]  # 마스킹
    assert r.log_tail("../etc/passwd", 10)["error"]  # 화이트리스트 외 거부
