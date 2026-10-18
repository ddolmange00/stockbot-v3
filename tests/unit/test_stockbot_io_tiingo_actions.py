"""DAT-13 US 과거 기업행위 원천 — Tiingo EOD 행의 ``splitFactor``·``divCash`` → events.v1 → 원장 1층 · 백필 job.

전부 오프라인: HTTP 는 `httpx.MockTransport`(응답 행 모양 = Tiingo EOD 문서의 칸 — ``tests/unit/test_backfill_us_history.py``
와 같은 모양, 값은 지어낸 것), symbol master 는 `stockcore.symbol_resolve` 를 바꿔 끼운다, lake 는 `tmp_path` 의 격리 lake.
"""

from __future__ import annotations

import json
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.jobs import backfill_corporate_actions as backfill
from stockbot_io.jobs import commit_corporate_actions as commit_job
from stockbot_io.normalize.corporate_actions import raw_actions_from_events, tiingo_share_ratio
from stockbot_io.normalize.events import event_row
from stockbot_io.providers.base import CallBudget, ProviderError, RawRequest
from stockbot_io.providers.us import tiingo_actions
from stockbot_io.providers.us.tiingo_daily import TiingoClient

KST = timezone(timedelta(hours=9))
KEY = "fictional-tiingo-key-000"
US_IDS = {"AAPL": "US-000000015", "FICT": "US-000000789"}


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


#: 2026-10-03(토) 20:00 KST.
RUN = ns(datetime(2026, 10, 3, 20, 0, tzinfo=KST))
#: US master 가 아는 첫 순간(bootstrap) — 그 전 날짜의 판정은 UNKNOWN.
US_MASTER_FROM = ns(datetime(2026, 10, 2, 19, 55, tzinfo=KST))


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    seen: list[tuple[str, int]] = []

    def resolve(root, market, symbols, *, provider, at_ns, **_kw):
        assert root and market == "US" and provider == "kis"
        seen.extend((s, at_ns) for s in symbols)
        return [
            {"symbol": s, "status": "RESOLVED", "instrument_id": US_IDS[s]}
            if s in US_IDS and at_ns >= US_MASTER_FROM
            else {"symbol": s, "status": "UNKNOWN", "instrument_id": None}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    return seen


def bar(day: str, close: float, *, split: float = 1.0, cash: float = 0.0) -> dict[str, Any]:
    """Tiingo EOD 응답 한 행(문서의 칸 전부 — 조정값 ``adj*`` 포함)."""
    return {
        "date": f"{day}T00:00:00.000Z", "close": close, "high": close, "low": close, "open": close,
        "volume": 1000, "adjClose": close / 2, "adjHigh": close / 2, "adjLow": close / 2,
        "adjOpen": close / 2, "adjVolume": 2000, "divCash": cash, "splitFactor": split,
    }  # fmt: skip


ROWS = {
    "AAPL": [
        bar("2014-05-08", 592.33, cash=3.29),
        bar("2014-06-06", 645.57),
        bar("2014-06-09", 93.70, split=7.0),
        bar("2020-08-31", 129.04, split=4.0),
        bar("2025-08-11", 227.18, cash=0.26),
    ],
    "FICT": [
        bar("2016-03-01", 3.0, split=0.0666667),  # 1:15 병합 — 반올림해 적힌 계수
        bar("2017-01-03", 5.0, split=1.23456789012),  # 주식수 비율로 읽히지 않는 계수
        bar("2017-01-04", 5.0, split=-1.0),  # 손상
        bar("2018-02-01", 5.0, split=2.0, cash=0.1),  # 한 세션에 분할과 배당
    ],
}


class Tiingo:
    """모의 Tiingo: ``/tiingo/daily/<ticker>/prices``, 인증 = ``Token`` 헤더만."""

    def __init__(
        self, rows: dict[str, list[dict[str, Any]]], *, unknown: frozenset[str] = frozenset()
    ) -> None:
        self.rows, self.unknown = rows, unknown
        self.calls: list[httpx.URL] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        assert request.headers["authorization"] == f"Token {KEY}"
        assert KEY not in str(request.url)
        self.calls.append(request.url)
        ticker = request.url.path.split("/")[-2].upper()
        if ticker in self.unknown:
            return httpx.Response(404, json={"detail": "Error: Ticker not found"})
        return httpx.Response(200, json=self.rows.get(ticker, []))


class Clock:
    def __init__(self) -> None:
        self.t = 0.0
        self.slept: list[float] = []

    def monotonic(self) -> float:
        return self.t

    def sleep(self, seconds: float) -> None:
        self.slept.append(seconds)
        self.t += seconds


def paced(handler: Tiingo, clock: Clock, budget: int = 10) -> tiingo_actions.PacedTiingo:
    client = TiingoClient(
        KEY, httpx.Client(transport=httpx.MockTransport(handler)), now_ns=lambda: RUN
    )
    return tiingo_actions.PacedTiingo(
        client, budget=CallBudget(budget), monotonic=clock.monotonic, sleep=clock.sleep
    )


def provider_report(symbol: str, handler: Tiingo | None = None, *, master: str | None = "m"):
    source = tiingo_actions.TiingoActionsProvider(
        paced(handler or Tiingo(ROWS), Clock()), symbol=symbol, start=date(2010, 1, 4),
        end=date(2026, 10, 2), symbol_master=master,
    )  # fmt: skip
    return source.normalize_report(source.fetch(RawRequest("US", "2026-10-02")))


# ── 계수 읽기 ────────────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    ("stated", "expected"),
    [
        (7.0, (7, 1)),
        (4, (4, 1)),
        (0.1, (1, 10)),
        (1.5, (3, 2)),
        (1.05, (21, 20)),
        (0.004, (1, 250)),
        (0.0666667, (1, 15)),  # 7자리로 반올림해 적힌 1/15
        (0.06666666666666667, (1, 15)),  # double 최단 표기
        (0.3333333333333333, (1, 3)),
        (1.23456789012, None),  # 적힌 정밀도 안에 ≤1000 정수 쌍이 없다 — 분할이 아니다
        (1.0, None),
        (0.0, None),
        (-2.0, None),
        (True, None),
        ("4", None),  # JSON 수치만
    ],
)
def test_split_factor_reads_as_the_stated_share_ratio_only(stated, expected) -> None:
    assert tiingo_share_ratio(stated) == expected


# ── provider ─────────────────────────────────────────────────────────────────


def test_provider_emits_split_and_dividend_events_at_receipt_without_prices(resolver) -> None:
    report = provider_report("AAPL")
    by_id = {r["source_event_id"]: r for r in report.rows}
    assert sorted(by_id) == [
        "dividend:AAPL:2014-05-08", "dividend:AAPL:2025-08-11",
        "split:AAPL:2014-06-09", "split:AAPL:2020-08-31",
    ]  # fmt: skip
    split = by_id["split:AAPL:2014-06-09"]
    # PIT: Tiingo 는 공표 시각이 없다 — 받은 순간(2026)이 공개 시각이다(2014 가 아니다).
    assert split["availability_policy"] == "EXACT"
    assert split["available_at_ns"] == split["ingested_at_ns"] == RUN
    assert split["source_id"] == "tiingo_actions" and split["source_event_kind"] == "TIINGO:split"
    payload = json.loads(split["payload_json"])
    assert payload["row"] == {"date": "2014-06-09", "splitFactor": 7.0}, (
        "원가·조정값은 사건이 아니다"
    )
    # 2014 의 티커는 master 가 모른다(US 이력 = bootstrap 부터) → 받은 순간 판정 + DEGRADED.
    assert payload["resolved_at"] == "RECEIPT" and split["quality"] == "DEGRADED"
    assert split["instrument_id"] == "US-000000015"
    assert any(at < US_MASTER_FROM for _s, at in resolver), "사건 날짜에 먼저 판정했다"
    assert json.loads(by_id["dividend:AAPL:2025-08-11"]["payload_json"])["row"] == {
        "date": "2025-08-11", "divCash": 0.26,
    }  # fmt: skip
    assert report.counts == {"dividend": 2, "split": 2}
    assert report.source_revisions[0].startswith("tiingo_actions:2026-10-02:aapl/prices:")


def test_provider_reports_bad_fields_and_unresolved_symbols_without_rows() -> None:
    report = provider_report("FICT")
    kinds = sorted(r["source_event_id"] for r in report.rows)
    # 손상(-1) 은 행이 없고 사유로 남는다. 주식수 비율이 아닌 계수도 **사건**으로는 남는다(원장 행 여부는 1층이 정한다).
    assert kinds == [
        "dividend:FICT:2018-02-01", "split:FICT:2016-03-01",
        "split:FICT:2017-01-03", "split:FICT:2018-02-01",
    ]  # fmt: skip
    assert any("splitFactor -1.0" in line for line in report.skipped)
    unknown = provider_report("ZZZQ", Tiingo({"ZZZQ": ROWS["AAPL"]}))
    assert unknown.rows == [] and unknown.unresolved_symbols == ["ZZZQ:UNKNOWN"]


def test_paced_client_waits_between_calls_and_obeys_the_budget() -> None:
    clock = Clock()
    handler = Tiingo(ROWS)
    client = paced(handler, clock, budget=2)
    client.prices("AAPL", date(2010, 1, 4), date(2026, 10, 2))
    client.prices("FICT", date(2010, 1, 4), date(2026, 10, 2))
    assert clock.slept == [tiingo_actions.DEFAULT_MIN_INTERVAL_S]
    with pytest.raises(ProviderError, match="예산 2회 소진"):
        client.prices("AAPL", date(2010, 1, 4), date(2026, 10, 2))
    assert len(handler.calls) == 2
    assert dict(handler.calls[0].params) == {
        "startDate": "2010-01-04", "endDate": "2026-10-02", "format": "json", "resampleFreq": "daily",
    }  # fmt: skip


# ── 원장 1층 ─────────────────────────────────────────────────────────────────


def test_ledger_rows_split_by_stated_ratio_dividend_without_amount() -> None:
    events = provider_report("FICT").rows + provider_report("AAPL").rows
    out = raw_actions_from_events(events)
    got = {(r["action_id"].split(":")[2], r["ex_date"], r["action_kind"]): r for r in out.rows}
    assert {k: (r["ratio_num"], r["ratio_den"]) for k, r in got.items()} == {
        ("AAPL", "2014-05-08", "DIVIDEND"): (None, None),
        ("AAPL", "2014-06-09", "SPLIT"): (7, 1),
        ("AAPL", "2020-08-31", "SPLIT"): (4, 1),
        ("AAPL", "2025-08-11", "DIVIDEND"): (None, None),
        ("FICT", "2016-03-01", "REVERSE_SPLIT"): (1, 15),
        # 한 세션의 분할과 배당 = 두 원장 행(action_id 가 다르다).
        ("FICT", "2018-02-01", "SPLIT"): (2, 1),
        ("FICT", "2018-02-01", "DIVIDEND"): (None, None),
    }
    split = got[("AAPL", "2014-06-09", "SPLIT")]
    assert split["action_id"] == "tiingo_actions:split:AAPL:2014-06-09:e0"
    assert split["availability_policy"] == "EXACT" and split["available_at_ns"] == RUN
    assert split["quality"] == "DEGRADED", "받은 순간 판정의 표지를 잇는다"
    dividend = got[("AAPL", "2025-08-11", "DIVIDEND")]
    # 통화를 말하지 않는 금액은 금액이 아니다 — 원장은 배당락일만, 금액은 events payload 에.
    assert (dividend["cash_amount_raw"], dividend["currency"]) == (None, None)
    assert any("주식수 비율이 아니다" in reason for reason in out.skipped)


# ── 백필 job · 커밋 ──────────────────────────────────────────────────────────


def lake(tmp_path: Path) -> Path:
    root = tmp_path / "lake" / "canonical"
    root.mkdir(parents=True, exist_ok=True)
    return root


def run_backfill(
    tmp_path: Path, handler: Tiingo, *extra: str, environ=None, clock: Clock | None = None
) -> int:
    clock = clock or Clock()
    return backfill.main(
        ["--source", "tiingo_actions", "--lake-root", str(lake(tmp_path)), "--symbol-master", "m",
         "--ledger", str(tmp_path / "tiingo_actions.json"), "--no-gc", *extra],
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ=environ if environ is not None else {"TIINGO_API_KEY": KEY},
        now_ns=lambda: RUN, sleep=clock.sleep, monotonic=clock.monotonic,
    )  # fmt: skip


def test_backfill_one_call_per_symbol_resumes_and_feeds_the_us_ledger(tmp_path, capsys) -> None:
    handler = Tiingo(ROWS, unknown=frozenset({"GONE"}))
    clock = Clock()
    code = run_backfill(tmp_path, handler, "--symbols", "aapl,FICT,GONE", "--commit", clock=clock)
    assert code == backfill.EXIT_PROVIDER, "404 단위는 FAILED — 다음 실행이 다시"
    assert len(handler.calls) == 3 and clock.slept == [75.0, 75.0]
    doc = json.loads((tmp_path / "tiingo_actions.json").read_text(encoding="utf-8"))
    assert {u: v["status"] for u, v in doc["units"].items()} == {
        "tiingo:AAPL:2010-01-04": "DONE", "tiingo:FICT:2010-01-04": "DONE", "tiingo:GONE:2010-01-04": "FAILED",
    }  # fmt: skip
    assert doc["calls_by_utc_day"] == {"2026-10-03": 3}
    out = capsys.readouterr()
    assert KEY not in out.out + out.err
    root = tmp_path / "lake" / "canonical"
    events = stockcore.lake_read_rows(
        str(root), "events", "market=US/source=tiingo_actions/period=2026"
    )
    assert len(events["rows"]) == 8 and {r["source_id"] for r in events["rows"]} == {
        "tiingo_actions"
    }
    # 다시: 끝난 종목은 부르지 않는다(월 고유 한도) — 실패한 것만.
    handler.calls.clear()
    assert (
        run_backfill(tmp_path, handler, "--symbols", "AAPL,FICT,GONE", "--commit")
        == backfill.EXIT_PROVIDER
    )
    assert [u.path for u in handler.calls] == ["/tiingo/daily/gone/prices"]
    # events → 원장(US commit job): 분할은 적힌 비율로, 배당은 배당락일만.
    assert (
        commit_job.main(
            ["--market", "US", "--lake-root", str(root), "--commit", "--no-gc"], now_ns=lambda: RUN
        )
        == 0
    )
    ledger = {}
    for year in ("2014", "2016", "2018", "2020", "2025"):
        for r in stockcore.lake_read_rows(
            str(root), "corporate_actions", f"market=US/period={year}"
        )["rows"]:
            ledger[(r["instrument_id"], r["ex_date"], r["action_kind"])] = (
                r["ratio_num"],
                r["ratio_den"],
            )
    assert ledger[("US-000000015", "2014-06-09", "SPLIT")] == (7, 1)
    assert ledger[("US-000000789", "2016-03-01", "REVERSE_SPLIT")] == (1, 15)
    assert ledger[("US-000000015", "2025-08-11", "DIVIDEND")] == (None, None)
    assert len(ledger) == 7
    # 재실행 = 새 generation 없음.
    before = stockcore.lake_current_generation(
        str(root), "corporate_actions", "market=US/period=2014"
    )
    assert (
        commit_job.main(
            ["--market", "US", "--lake-root", str(root), "--commit", "--no-gc"], now_ns=lambda: RUN
        )
        == 0
    )
    assert (
        stockcore.lake_current_generation(str(root), "corporate_actions", "market=US/period=2014")
        == before
    )


def test_backfill_stops_at_the_daily_cap_and_defaults_to_the_runner_universe(
    tmp_path, capsys
) -> None:
    handler = Tiingo({})
    assert (
        run_backfill(tmp_path, handler, "--daily-cap", "2", "--pause-seconds", "0", "--commit") == 0
    )
    assert len(handler.calls) == 2
    out = capsys.readouterr().out
    assert "일 호출 상한에 닿아 멈춤" in out
    doc = json.loads((tmp_path / "tiingo_actions.json").read_text(encoding="utf-8"))
    # 기본 종목 = US 러너 유니버스 135 + SPY.
    assert "남은 단위 134/136" in out and "tiingo:SPY:2010-01-04" not in [
        u for u, v in doc["units"].items() if v["status"] == "DONE"
    ]


def test_backfill_usage_errors(tmp_path) -> None:
    handler = Tiingo(ROWS)
    assert (
        run_backfill(tmp_path, handler, "--symbols", "AAPL", "--api-key-env", "POLYGON_API_KEY")
        == backfill.EXIT_USAGE
    )
    assert (
        run_backfill(tmp_path, handler, "--symbols", "AAPL", "--from", "2009-12-31")
        == backfill.EXIT_USAGE
    )
    many = ",".join(f"S{i}" for i in range(501))
    assert run_backfill(tmp_path, handler, "--symbols", many) == backfill.EXIT_USAGE
    assert backfill.main(
        ["--source", "dart_ds005", "--from", "2024-01-01", "--lake-root", str(lake(tmp_path)),
         "--ledger", str(tmp_path / "m.json"), "--symbols", "AAPL"],
        environ={"DART_API_KEY": "d"},
    ) == backfill.EXIT_USAGE  # fmt: skip
    assert handler.calls == []


def test_symbols_file_reads_one_per_line_with_comments(tmp_path) -> None:
    listing = tmp_path / "symbols.txt"
    listing.write_text("# 2차 묶음\naapl\n\nFICT  # 주석\n", encoding="utf-8")
    handler = Tiingo(ROWS)
    assert (
        run_backfill(tmp_path, handler, "--symbols-file", str(listing), "--pause-seconds", "0") == 0
    )
    assert sorted(u.path for u in handler.calls) == [
        "/tiingo/daily/aapl/prices",
        "/tiingo/daily/fict/prices",
    ]


def tiingo_event(symbol: str, day: str, split: float) -> dict[str, Any]:
    return event_row(
        source_id="tiingo_actions", source_event_id=f"split:{symbol}:{day}", event_kind="CORPORATE_ACTION",
        source_event_kind="TIINGO:split", instrument_id=US_IDS[symbol],
        payload={"type": "split", "symbol": symbol, "ticker": symbol.lower(), "row": {"date": day, "splitFactor": split}},
        ingested_at_ns=RUN, available_at_ns=RUN,
    )  # fmt: skip


def test_a_session_without_a_date_makes_no_row() -> None:
    event = tiingo_event("AAPL", "2014-06-09", 7.0)
    payload = json.loads(event["payload_json"])
    payload["row"]["date"] = "not-a-day"
    broken = {**event, "payload_json": json.dumps(payload)}
    out = raw_actions_from_events([broken])
    assert out.rows == [] and out.skipped == {"tiingo split: 세션 날짜 없음": 1}


def test_a_symbol_held_by_another_security_on_the_event_date_resolves_at_receipt(monkeypatch) -> None:
    """DAT-30: Tiingo stamps past rows with today's symbol (measured: Barrick's 2010 dividends under B, Barnes
    Group's ticker then). With history in the ledger the event date names the earlier holder — receipt wins."""

    def resolve(root, market, symbols, *, provider, at_ns, **_kw):
        holder = "US-000000999" if at_ns < US_MASTER_FROM else US_IDS.get(symbols[0])
        return [{"symbol": s, "status": "RESOLVED", "instrument_id": holder} for s in symbols]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    report = provider_report("AAPL")
    old = next(r for r in report.rows if r["source_event_id"] == "split:AAPL:2014-06-09")
    assert old["instrument_id"] == US_IDS["AAPL"], "not the earlier holder"
    assert old["quality"] == "DEGRADED" and json.loads(old["payload_json"])["resolved_at"] == "RECEIPT"
    assert report.receipt_over_event >= 1
