"""us_market_brief(전일 미국장 일 캐시) + surface_export us_market 투영 + DevStatusReader 테스트."""
from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.analysis.us_market_brief import (
    US_MARKET_BRIEF_FILENAME,
    US_MARKET_BRIEF_SCHEMA_VERSION,
    _enrich_upcoming_earnings,
    refresh_us_market_brief,
)

_NOW = datetime(2026, 7, 19, 1, 0, tzinfo=UTC)  # KST 10:00


def _fetch_stub(calls: list):
    def fetch(path: str, params: dict) -> object:
        calls.append(path)
        if path == "/quote":
            return {"c": 560.0, "pc": 550.0, "dp": 1.82, "o": 552.0, "h": 561.0, "l": 551.0, "t": 1789000000}
        return [{"headline": "Fed holds rates", "source": "Reuters", "datetime": 1789000000, "id": 1,
                 "url": "https://reuters.com/x", "summary": "FOMC kept rates unchanged."}]
    return fetch


def _patched_client(monkeypatch, calls):
    from stockbot.markets.us.sources import finnhub_client as fc
    monkeypatch.setattr(fc, "_default_fetch", lambda key: _fetch_stub(calls))


def test_refresh_fetches_once_per_kst_day(tmp_path, monkeypatch):
    calls: list = []
    _patched_client(monkeypatch, calls)
    b1 = refresh_us_market_brief("k", tmp_path, now=_NOW)
    assert b1 is not None and b1["kst_date"] == "2026-07-19"
    assert b1["schema_version"] == US_MARKET_BRIEF_SCHEMA_VERSION
    assert len(b1["quotes"]) == 3 and b1["news"][0]["headline"] == "Fed holds rates"
    # 섹터 로테이션 11종(SPDR ETF) + 뉴스 url/summary(클릭 이동·해석 재료).
    assert len(b1["sectors"]) == 11
    assert b1["news"][0]["url"] == "https://reuters.com/x"
    assert b1["news"][0]["summary"].startswith("FOMC")
    n_first = len(calls)
    assert n_first == 16  # quote 3 + sector 11 + earnings 1 + news 1
    # 같은 날 재호출 = fetch 0(캐시 직독)
    b2 = refresh_us_market_brief("k", tmp_path, now=_NOW)
    assert len(calls) == n_first and b2["kst_date"] == "2026-07-19"
    # 파일 영속 확인
    disk = json.loads((tmp_path / US_MARKET_BRIEF_FILENAME).read_text(encoding="utf-8"))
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
    from stockbot.markets.us.sources import finnhub_client as fc
    def _boom(key):
        def fetch(path, params):
            raise RuntimeError("finnhub down")
        return fetch
    monkeypatch.setattr(fc, "_default_fetch", _boom)
    nxt = datetime(2026, 7, 20, 1, 0, tzinfo=UTC)
    got = refresh_us_market_brief("k", tmp_path, now=nxt)
    assert got is not None and got["kst_date"] == "2026-07-19"


def test_upcoming_earnings_joins_only_exact_prior_fiscal_quarter() -> None:
    class Client:
        def __init__(self) -> None:
            self.calls: list[dict] = []

        def fetch_company_earnings(self, **kwargs):
            self.calls.append(kwargs)
            return [
                {"period": "2025-06-30", "symbol": "MSFT", "quarter": 3,
                 "year": 2025, "eps_actual": 8.8},
                {"period": "2025-06-30", "symbol": "AAPL", "quarter": 3,
                 "year": 2025, "eps_actual": -0.2},
                # 더 가까운 날짜라도 다른 fiscal quarter는 비교 대상이 아니다.
                {"period": "2025-09-30", "symbol": "AAPL", "quarter": 4,
                 "year": 2025, "eps_actual": 9.9},
            ]

    client = Client()
    rows = _enrich_upcoming_earnings(client, [{
        "date": "2026-07-30", "symbol": "AAPL", "quarter": 3, "year": 2026,
        "eps_estimate": 1.1, "revenue_estimate": None,
    }])

    assert rows[0]["eps_prior_year_actual"] == -0.2
    assert rows[0]["eps_prior_year_period"] == "2025-06-30"
    assert rows[0]["eps_yoy_status"] == "TURN_TO_PROFIT"
    assert rows[0]["eps_yoy_delta"] == 1.3
    assert rows[0]["eps_yoy_pct"] is None  # 적자 분모 %는 내지 않는다
    assert client.calls[0]["symbol"] == "AAPL"
    assert client.calls[0]["raise_on_error"] is True


def test_upcoming_earnings_missing_identity_and_daily_limit_stay_honest() -> None:
    class Client:
        def __init__(self) -> None:
            self.calls: list[str] = []

        def fetch_company_earnings(self, **kwargs):
            self.calls.append(kwargs["symbol"])
            return [{"period": "2025-06-30", "symbol": kwargs["symbol"],
                     "quarter": 3, "year": 2025,
                     "eps_actual": -1.0}]

    client = Client()
    rows = _enrich_upcoming_earnings(client, [
        {"date": "2026-07-20", "symbol": "NOID", "eps_estimate": 1.0},
        {"date": "2026-07-21", "symbol": "FIRST", "quarter": 3, "year": 2026,
         "eps_estimate": -0.5},
        {"date": "2026-07-22", "symbol": "CAPPED", "quarter": 3, "year": 2026,
         "eps_estimate": 2.0},
    ], limit=2)

    assert rows[0]["eps_yoy_reason"] == "FISCAL_IDENTITY_MISSING"
    assert rows[1]["eps_yoy_status"] == "LOSS_NARROWING"
    assert rows[2]["eps_yoy_reason"] == "DISPLAY_ENRICHMENT_LIMIT"
    assert client.calls == ["FIRST"]


# ── DevStatusReader ────────────────────────────────────────────────────────────


def test_old_schema_cache_refetches_same_day(tmp_path, monkeypatch):
    # 구 스키마(sectors 키 부재) 오늘자 캐시 = stale 취급 → 재fetch 로 신 필드 채움.
    calls: list = []
    _patched_client(monkeypatch, calls)
    (tmp_path / US_MARKET_BRIEF_FILENAME).write_text(json.dumps({
        "kst_date": "2026-07-19", "fetched_at_utc": "x", "quotes": [], "news": []}))
    got = refresh_us_market_brief("k", tmp_path, now=_NOW)
    assert got is not None and len(got["sectors"]) == 11 and len(calls) == 16


# ── R5: FRED 경제지표 캘린더 + 이벤트일 로더 ─────────────────────────────────────────────
def test_fred_client_filters_and_window():
    from stockbot.markets.us.sources.fred_client import fetch_us_econ_calendar
    payload = {"release_dates": [
        {"date": "2026-07-20", "release_name": "Consumer Price Index"},
        {"date": "2026-07-21", "release_name": "Some Obscure Release"},   # 화이트리스트 밖
        {"date": "2026-08-30", "release_name": "Employment Situation"},   # 윈도우 밖
        {"date": "2026-07-22", "release_name": "FOMC Press Conference"},
    ]}
    rows = fetch_us_econ_calendar("k", from_date="2026-07-19", to_date="2026-08-02",
                                  fetch_fn=lambda a, b: payload)
    assert [r["name"] for r in rows] == ["Consumer Price Index", "FOMC Press Conference"]
    assert fetch_us_econ_calendar("", from_date="a", to_date="b") == []  # 키 부재 = []


def test_brief_includes_econ_and_event_soon(tmp_path, monkeypatch):
    calls: list = []
    _patched_client(monkeypatch, calls)
    from stockbot.markets.us.sources import fred_client as fc
    monkeypatch.setattr(fc, "fetch_us_econ_calendar",
                        lambda key, *, from_date, to_date, limit=30, fetch_fn=None: [
                            {"date": "2026-07-20", "name": "Consumer Price Index"}])
    b = refresh_us_market_brief("k", tmp_path, now=_NOW, fred_api_key="fk")
    assert b["econ_calendar"] == [{"date": "2026-07-20", "name": "Consumer Price Index"}]
    from stockbot.analysis.us_market_brief import load_us_event_soon
    # _NOW = KST 2026-07-19 → 내일(07-20) CPI = 이벤트 임박 True
    assert load_us_event_soon(tmp_path, now=_NOW) is True
    # 이틀 뒤 기준이면 False
    from datetime import UTC, datetime
    assert load_us_event_soon(tmp_path, now=datetime(2026, 7, 22, 1, 0, tzinfo=UTC)) is False
    assert load_us_event_soon(tmp_path / "none", now=_NOW) is False  # 캐시 부재 = False


def _fred_stub(monkeypatch, rows):
    from stockbot.markets.us.sources import fred_client as fc
    monkeypatch.setattr(
        fc, "fetch_us_econ_calendar",
        lambda key, *, from_date, to_date, limit=30, fetch_fn=None: list(rows),
    )


def test_macro_collection_failure_keeps_econ_calendar_and_event_gate(tmp_path, monkeypatch):
    """None = 미제공 → 캐시 econ_calendar 보존(불타기 보류 게이트가 조용히 꺼지지 않는다)."""
    from stockbot.analysis.us_market_brief import load_us_event_soon

    calls: list = []
    _patched_client(monkeypatch, calls)
    _fred_stub(monkeypatch, [{"date": "2026-07-20", "name": "Consumer Price Index"}])
    refresh_us_market_brief("k", tmp_path, now=_NOW, fred_api_key="fk")
    assert load_us_event_soon(tmp_path, now=_NOW) is True

    nxt = datetime(2026, 7, 20, 1, 0, tzinfo=UTC)  # KST 2026-07-20 → 윈도우 {07-20, 07-21}
    _fred_stub(monkeypatch, [])  # 수집 실패(키 부재·소스 장애) = 확인된 빈 일정이 아니다
    got = refresh_us_market_brief(
        "k", tmp_path, now=nxt, fred_api_key=None, official_macro_rows=None
    )

    assert got["kst_date"] == "2026-07-20"
    assert got["econ_calendar"] == [{"date": "2026-07-20", "name": "Consumer Price Index"}]
    assert load_us_event_soon(tmp_path, now=nxt) is True


def test_verified_empty_macro_calendar_still_clears_econ(tmp_path, monkeypatch):
    """[] = 확인된 빈 일정 → 덮어쓰기 허용(정상 갱신 경로는 막지 않는다)."""
    from stockbot.analysis.us_market_brief import load_us_event_soon

    calls: list = []
    _patched_client(monkeypatch, calls)
    _fred_stub(monkeypatch, [{"date": "2026-07-20", "name": "Consumer Price Index"}])
    refresh_us_market_brief("k", tmp_path, now=_NOW, fred_api_key="fk")

    nxt = datetime(2026, 7, 20, 1, 0, tzinfo=UTC)
    got = refresh_us_market_brief("k", tmp_path, now=nxt, official_macro_rows=[])

    assert got["econ_calendar"] == []
    assert load_us_event_soon(tmp_path, now=nxt) is False


def test_official_rows_that_project_to_zero_do_not_blank_the_calendar(tmp_path, monkeypatch):
    calls: list = []
    _patched_client(monkeypatch, calls)
    _fred_stub(monkeypatch, [{"date": "2026-07-20", "name": "Consumer Price Index"}])
    refresh_us_market_brief("k", tmp_path, now=_NOW, fred_api_key="fk")

    nxt = datetime(2026, 7, 20, 1, 0, tzinfo=UTC)
    got = refresh_us_market_brief(
        "k", tmp_path, now=nxt, official_macro_rows=[{"event_id": "X", "kind": ""}]
    )

    assert got["econ_calendar"] == [{"date": "2026-07-20", "name": "Consumer Price Index"}]


# ── S3-8: 이벤트 게이트 3상(정상 True/False vs 판독 실패) ─────────────────────────────


def _seed_calendar(tmp_path, dates: list[str]) -> None:
    (tmp_path / US_MARKET_BRIEF_FILENAME).write_text(
        json.dumps({"kst_date": "2026-07-19",
                    "econ_calendar": [{"date": d, "name": "CPI"} for d in dates]}),
        encoding="utf-8",
    )


def test_event_gate_separates_no_event_from_unreadable(tmp_path):
    """구 로더는 ``except → False`` 라 "일정 없음"과 "못 읽음"이 한 값이었다(fail-open).
    3상 판독은 셋을 분리한다 — 소비자가 각자 보수 방향으로 접는다."""
    from stockbot.analysis.us_market_brief import load_us_event_soon, read_us_event_soon

    # ① 캐시 부재 = inert(판독 실패 아님 — 미가동 환경에서 US 신규 진입을 영구 정지시키지 않는다)
    assert read_us_event_soon(tmp_path / "none", now=_NOW) is False
    assert load_us_event_soon(tmp_path / "none", now=_NOW) is False

    # ② 정상 판독
    _seed_calendar(tmp_path, ["2026-07-20"])
    assert read_us_event_soon(tmp_path, now=_NOW) is True
    _seed_calendar(tmp_path, ["2026-08-30"])
    assert read_us_event_soon(tmp_path, now=_NOW) is False

    # ③ 파손 JSON = 판독 실패(None) — KR 불리언 뷰는 보수(True)로 접는다
    (tmp_path / US_MARKET_BRIEF_FILENAME).write_text("{not json", encoding="utf-8")
    assert read_us_event_soon(tmp_path, now=_NOW) is None
    assert load_us_event_soon(tmp_path, now=_NOW) is True

    # ④ 봉투는 있는데 캘린더 축 결손(구 스키마·부분 기록) = 없음으로 강등하지 않는다
    (tmp_path / US_MARKET_BRIEF_FILENAME).write_text(
        json.dumps({"kst_date": "2026-07-19"}), encoding="utf-8",
    )
    assert read_us_event_soon(tmp_path, now=_NOW) is None
    assert load_us_event_soon(tmp_path, now=_NOW) is True

    # ⑤ 확인된 빈 일정은 여전히 False(정상 판독 — UNREADABLE 로 과보수화하지 않는다)
    _seed_calendar(tmp_path, [])
    assert read_us_event_soon(tmp_path, now=_NOW) is False


def test_event_gate_counts_only_official_schedule_rows(tmp_path):
    """게이트 권위 = 공식 일정만(감사 A7 회귀 락).

    비문서화 무료 export 의 보조 전용 행이 게이트 일수를 만들면, 스위치 하나로 비공식 소스가
    신규 진입 보류를 결정하게 된다.  보조 행은 표시·예상 축으로만 쓴다."""
    from stockbot.analysis.us_market_brief import read_us_event_soon

    (tmp_path / US_MARKET_BRIEF_FILENAME).write_text(
        json.dumps({"kst_date": "2026-07-19", "econ_calendar": [
            {"date": "2026-07-20", "name": "CPI", "quality": "SUPPLEMENTAL_CONSENSUS_ONLY"},
        ]}),
        encoding="utf-8",
    )
    assert read_us_event_soon(tmp_path, now=_NOW) is False

    (tmp_path / US_MARKET_BRIEF_FILENAME).write_text(
        json.dumps({"kst_date": "2026-07-19", "econ_calendar": [
            {"date": "2026-07-20", "name": "CPI", "quality": "SUPPLEMENTAL_CONSENSUS_ONLY"},
            {"date": "2026-07-20", "name": "CPI",
             "quality": "OFFICIAL_SCHEDULE_SUPPLEMENTAL_CONSENSUS"},
        ]}),
        encoding="utf-8",
    )
    assert read_us_event_soon(tmp_path, now=_NOW) is True


def test_bea_release_row_arms_the_event_gate(tmp_path, monkeypatch):
    """W11-A: BEA 발표일정 행(``quality=OFFICIAL_SCHEDULE``)이 이벤트 임박을 **발화**한다.

    이것이 owner 가 승인한 동작 변경이다 — GDP/PCE 날의 US 신규 진입 보류·KR 피라미딩 ADD 거부
    (보수 방향). 이 락이 없으면 BEA 축을 켜도 게이트가 그 행을 못 보는 배선 결손이 조용히 남는다.
    """
    from stockbot.analysis.us_market_brief import read_us_event_soon

    calls: list = []
    _patched_client(monkeypatch, calls)
    _fred_stub(monkeypatch, [])
    refresh_us_market_brief(
        "k", tmp_path, now=_NOW, fred_api_key="fk",
        official_macro_rows=[{
            "event_id": "US:BEA:GDP:2026-07-20",
            "kind": "GDP",
            "country": "US",
            "scheduled_at_utc": "2026-07-20T12:30:00Z",
            "schedule_source": "BEA",
            "quality": "OFFICIAL_SCHEDULE",
        }],
    )

    brief = json.loads((tmp_path / US_MARKET_BRIEF_FILENAME).read_text(encoding="utf-8"))
    assert [row["name"] for row in brief["econ_calendar"]] == ["GDP"]
    assert read_us_event_soon(tmp_path, now=_NOW) is True


def test_foreign_supplemental_rows_do_not_arm_the_event_gate(tmp_path, monkeypatch):
    """무회귀: 다통화 보존 뒤에도 비-US 보조 행은 게이트를 만들지 못한다(감사 A7 규칙 유지).

    1차 방어선은 소비 측 국가 필터(``refresh_desk_market_data._us_only``)이고, 여기서 잠그는 것은
    **그 필터가 뚫려도** SUPPLEMENTAL quality 행은 게이트 일수를 못 만든다는 두 번째 벽이다.
    """
    from stockbot.analysis.us_market_brief import read_us_event_soon

    calls: list = []
    _patched_client(monkeypatch, calls)
    _fred_stub(monkeypatch, [])
    refresh_us_market_brief(
        "k", tmp_path, now=_NOW, fred_api_key="fk",
        official_macro_rows=[{
            "event_id": "EUR:FAIRECONOMY_WEEKLY_EXPORT:GERMAN_PRELIM_CPI_M_M:2026-07-20",
            "kind": "GERMAN_PRELIM_CPI_M_M",
            "country": "EUR",
            "scheduled_at_utc": "2026-07-20T06:00:00Z",
            "schedule_source": "FAIRECONOMY_WEEKLY_EXPORT",
            "quality": "SUPPLEMENTAL_CONSENSUS_ONLY",
        }],
    )

    assert read_us_event_soon(tmp_path, now=_NOW) is False
