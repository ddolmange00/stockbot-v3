"""KOSPI 공포·탐욕 주가 강도·시장 폭의 본뜻(DAT-22 잔여 ①) — KRX 보드 이력 채움 · 52주 신고가·신저가 · job 배선.

전부 오프라인이다: KRX 는 `httpx.MockTransport`, lake·state 는 `tmp_path`, 시계와 거래일 표는 주입한다. 실 KRX 호출과
실제 `data/` 읽기·쓰기는 없다.

고정하는 계약:

* 이력 채움(`scripts/ops/backfill_krx_board.py`) — 이미 있는 행(이관분 등 다른 원천)은 건드리지 않고 없는 종목만 넣는다
  (그 종목의 체결 없음 표지도 쓰지 않는다), 그날 보드 표지 ``coverage:…:krx_openapi:ALL`` 이 있는 날은 부르지 않는다
  (이어 하기·멱등), 날 사이 쉼, 날 수 상한, provider 실패 = 받은 날까지 커밋하고 2
* 52주 신고가·신저가(`kr_highs_lows`) — D 이전 52주만(D 당일·뒤 봉 무시), 이력 부족·가격 불연속·기준가 불일치 종목은
  세지 않고 수만, 창 안 거래일에 보드 표지가 없으면(적재가 늦은 어제 포함) 행 없이 사유
* job — `--bars-root` 를 주면 받은 거래일마다 두 행(QTY, sample_n = 센 종목 수)
"""

from __future__ import annotations

import importlib.util
import json
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path
from typing import Any

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover - 미설치는 통과가 아니라 결함이다
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.derive import kr_highs_lows as hl
from stockbot_io.jobs import ingest_market_context as job
from stockbot_io.normalize.bars import bar_coverage_of, coverage_marker, session_open_ns
from stockbot_io.normalize.sessions import is_trading_session
from stockbot_io.providers.kr.krx_market_context import BoardQuote

_REPO = Path(__file__).resolve().parents[2]
KST = timezone(timedelta(hours=9))


def _load_script():
    spec = importlib.util.spec_from_file_location(
        "backfill_krx_board_under_test", _REPO / "scripts" / "ops" / "backfill_krx_board.py"
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


backfill = _load_script()


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


def weekdays(start: date, end: date) -> list[date]:
    out, day = [], start
    while day <= end:
        if is_trading_session("KR", day.isoformat()):
            out.append(day)
        day += timedelta(days=1)
    return out


def kr_close(day: date) -> int:
    return ns(datetime(day.year, day.month, day.day, 15, 30, tzinfo=KST))


# ── 이력 채움 ──────────────────────────────────────────────────────────────────

BF_DAYS = [date(2026, 9, 22), date(2026, 9, 23), date(2026, 9, 28)]
#: 2026-09-28 19:00 KST.
BF_NOW = ns(datetime(2026, 9, 28, 19, 0, tzinfo=KST))


def bf_calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
    assert market == "KR"
    return [(d, kr_close(d)) for d in BF_DAYS if start <= d <= end]


def board_row(code: str, bas_dd: str, close: int, *, traded: bool = True) -> dict[str, str]:
    price = str(close) if traded else "0"
    return {
        "BAS_DD": bas_dd, "ISU_CD": code, "MKT_NM": "KOSPI",
        "TDD_OPNPRC": price, "TDD_HGPRC": str(close + 10) if traded else "0",
        "TDD_LWPRC": str(close - 10) if traded else "0", "TDD_CLSPRC": price,
        "ACC_TRDVOL": "100" if traded else "0", "ACC_TRDVAL": "10000" if traded else "0",
        "CMPPREVDD_PRC": "0",
    }  # fmt: skip


def board_client(
    seen: list[str],
    *,
    fail: set[str] = frozenset(),
    no_trade: set[tuple[str, str]] = frozenset(),
) -> httpx.Client:
    """날마다 KOSPI 두 종목(005930 · 000660) + KOSDAQ 한 종목(035720). `fail` 날짜는 503(재시도 뒤에도),
    `no_trade` = (종목, 날짜) 체결 없음(가격·거래량 0)."""

    def handler(request: httpx.Request) -> httpx.Response:
        bas_dd = request.url.params["basDd"]
        seen.append(bas_dd)
        if bas_dd in fail:
            return httpx.Response(503)
        if request.url.path.endswith("stk_bydd_trd"):
            rows = [
                board_row(code, bas_dd, close, traded=(code, bas_dd) not in no_trade)
                for code, close in (("005930", 70_000), ("000660", 200_000))
            ]
        else:
            rows = [board_row("035720", bas_dd, 40_000)]
        return httpx.Response(200, json={"OutBlock_1": rows})

    return httpx.Client(transport=httpx.MockTransport(handler))


def migrated_row(code: str, day: date, close: int) -> dict[str, Any]:
    """이관분(`stock-migrate`) 모양 — 다른 원천, 수정주가, 거래대금 없음."""
    return {
        "instrument_id": code, "market": "KR", "ts_ns": session_open_ns("KR", day.isoformat()),
        "open": close, "high": close, "low": close, "close": close, "price_scale": 0,
        "volume": 1, "turnover": None, "pit_available_at_ns": BF_NOW - 10**12,
        "quality": "HEALTHY", "source_id": "kis_daily@membership=20260925_daily_history",
        "revision": 0,
    }  # fmt: skip


def bf_argv(tmp_path: Path, *extra: str) -> list[str]:
    return [
        "--lake-root", str(tmp_path / "lake" / "canonical"), "--state-dir", str(tmp_path / "state"),
        "--api-key-env", "KRX_TEST_KEY", "--sessions", "3", "--no-gc", *extra,
    ]  # fmt: skip


def bf_run(
    tmp_path: Path, seen: list[str], sleeps: list[float], *extra: str, **client_kw: Any
) -> int:
    with board_client(seen, **client_kw) as client:
        return backfill.main(
            bf_argv(tmp_path, *extra),
            client=client,
            now_ns=Clock(BF_NOW),
            environ={"KRX_TEST_KEY": "fictional-krx-key"},
            sessions=bf_calendar,
            sleep=sleeps.append,
        )


def test_backfill_adds_the_board_around_held_rows_and_resumes(tmp_path: Path) -> None:
    lake_root = tmp_path / "lake" / "canonical"
    # 이관분: 09-22 에 두 종목(수정주가 — 005930 은 KRX 원가와 다른 값). 표지 없음.
    stockcore.lake_commit_bars(
        str(lake_root), "KR", "D1", "2026-09-22",
        [migrated_row("000660", BF_DAYS[0], 200_000), migrated_row("005930", BF_DAYS[0], 35_000)],
        writer_id="test.migrate", source_revisions=["legacy:bars", "id-scheme:raw"], expected_prev=0,
    )  # fmt: skip
    seen: list[str] = []
    sleeps: list[float] = []
    # 날 수 상한 2 — 두 날만 부르고(보드 둘 = 호출 둘씩), 날 사이에 쉬고, 남은 날이 있어 4.
    # 09-22 의 000660 은 KRX 가 체결 없음이라 해도 이관분 행이 남는다(겨루지 않는다 — 표지도 쓰지 않는다. 쓰면 행과
    # 체결 없음이 한 봉을 두고 다퉈 커밋이 거부된다). 09-23 의 005930 체결 없음은 새 날이라 표지로 남는다.
    code = bf_run(
        tmp_path, seen, sleeps, "--max-fetch-days", "2",
        no_trade={("000660", "20260922"), ("005930", "20260923")},
    )  # fmt: skip
    assert code == backfill.EXIT_PARTIAL
    assert seen == ["20260922", "20260922", "20260923", "20260923"]
    assert sleeps == [1.0]
    outcome = stockcore.lake_read_bars(str(lake_root), "KR", "D1", "2026-09-22")
    by_key = {(r["instrument_id"], r["ts_ns"]): r for r in outcome["rows"]}
    d22, d23 = (session_open_ns("KR", d.isoformat()) for d in BF_DAYS[:2])
    for code in ("005930", "000660"):
        assert by_key[(code, d22)]["source_id"].startswith("kis_daily@")
    assert by_key[("005930", d22)]["close"] == 35_000
    assert by_key[("000660", d23)]["source_id"] == "krx_openapi"
    assert by_key[("035720", d22)]["close"] == 40_000  # KOSDAQ 보드도
    coverage = bar_coverage_of(outcome["source_revisions"])
    assert coverage.coverage[("D1", "2026-09-22")] == [("krx_openapi", "ALL")]
    assert ("D1", "2026-09-28") not in coverage.coverage
    assert ("D1", "2026-09-22", "000660") not in coverage.statuses
    assert coverage.statuses[("D1", "2026-09-23", "005930")] == "NO_TRADE"
    assert ("005930", d23) not in by_key
    manifests = [
        json.loads(p.read_text(encoding="utf-8"))
        for p in (tmp_path / "lake" / "jobs").glob("*.json")
    ]
    assert len(manifests) == 1 and manifests[0]["committed"]
    assert any(
        "2026-09-22: 보드 2행 · 이미 있던 종목 2개는 그대로(그중 종가가 KRX 와 다른 1개 · KRX 체결 없음 1개)"
        in line
        for line in manifests[0]["skipped"]
    )
    generation = stockcore.lake_current_generation(
        str(lake_root), "bars", "market=KR/tf=D1/period=2026-09"
    )

    # 다시 돌리면 남은 날(09-24)만 부른다.
    seen.clear()
    assert bf_run(tmp_path, seen, sleeps) == backfill.EXIT_OK
    assert seen == ["20260928", "20260928"]
    # 또 돌리면 호출 0 · 세대 그대로가 아니라 한 번 늘었다(09-24 커밋) — 그 뒤로는 그대로.
    moved = stockcore.lake_current_generation(
        str(lake_root), "bars", "market=KR/tf=D1/period=2026-09"
    )
    assert moved == generation + 1
    seen.clear()
    assert bf_run(tmp_path, seen, sleeps) == backfill.EXIT_OK
    assert seen == []
    assert (
        stockcore.lake_current_generation(str(lake_root), "bars", "market=KR/tf=D1/period=2026-09")
        == moved
    )
    log = (tmp_path / "state" / "logs" / "krx_board_backfill" / "KR-2026-09-28.log").read_text(
        encoding="utf-8"
    )
    assert "fictional-krx-key" not in log and "보드 표지 있음" in log


def test_backfill_stops_on_a_failed_day_and_keeps_what_it_took(tmp_path: Path) -> None:
    seen: list[str] = []
    sleeps: list[float] = []
    code = bf_run(tmp_path, seen, sleeps, fail={"20260923"})
    assert code == backfill.EXIT_PROVIDER
    # 실패한 날은 재시도(2번 더, 쉼을 늘리며) 뒤 멈추고, 그 뒤 날은 부르지 않는다. 앞선 날은 커밋됐다.
    assert "20260928" not in seen
    assert [s for s in sleeps if s != 1.0] == [backfill.RETRY_S, backfill.RETRY_S * 2]
    lake_root = tmp_path / "lake" / "canonical"
    coverage = bar_coverage_of(
        stockcore.lake_read_bars(str(lake_root), "KR", "D1", "2026-09-22")["source_revisions"]
    )
    assert set(coverage.coverage) == {("D1", "2026-09-22")}
    # 다음 실행이 이어서 채운다.
    seen.clear()
    assert bf_run(tmp_path, seen, sleeps) == backfill.EXIT_OK
    assert sorted(set(seen)) == ["20260923", "20260928"]


def test_backfill_refuses_a_non_krx_key_name_and_an_empty_key(tmp_path: Path) -> None:
    seen: list[str] = []
    with board_client(seen) as client:
        wrong = backfill.main(
            [*bf_argv(tmp_path), "--api-key-env", "KIS_QUOTE_APP_SECRET"],
            client=client, now_ns=Clock(BF_NOW), environ={"KIS_QUOTE_APP_SECRET": "x"},
            sessions=bf_calendar, sleep=lambda _s: None,
        )  # fmt: skip
        empty = backfill.main(
            bf_argv(tmp_path), client=client, now_ns=Clock(BF_NOW), environ={},
            sessions=bf_calendar, sleep=lambda _s: None,
        )  # fmt: skip
    assert wrong == backfill.EXIT_USAGE and empty == backfill.EXIT_USAGE and seen == []


# ── 52주 신고가·신저가 ─────────────────────────────────────────────────────────

#: 셈할 거래일(화) — 창 = 2025-09-23 ~ 2026-09-21.
DAY = date(2026, 9, 22)
WINDOW = weekdays(DAY - timedelta(days=hl.WINDOW_DAYS), DAY - timedelta(days=1))


def paths() -> dict[str, list[int | None]]:
    """종목 → 창 안 거래일마다 종가(None = 그날 봉 없음)."""
    n = len(WINDOW)
    return {
        "RISING": [1_000 + i for i in range(n)],
        "FALLING": [5_000 - i for i in range(n)],
        "FLAT": [2_000] * n,
        "SPLIT": [3_000] * (n // 2) + [1_500] * (n - n // 2),  # 무상증자 1:1 — 원가 이력에 계단
        "YOUNG": [None] * (n - 100) + [6_000] * 100,  # 상장 100거래일
        "REBASE": [4_000] * n,
    }


def bar(code: str, day: date, close: int, *, low: int | None = None, source: str = "krx_openapi"):
    return {
        "instrument_id": code, "market": "KR", "ts_ns": session_open_ns("KR", day.isoformat()),
        "open": close, "high": close + 5, "low": close - 5 if low is None else low, "close": close,
        "price_scale": 0, "volume": 100, "turnover": 10_000, "pit_available_at_ns": kr_close(day) + 10**12,
        "quality": "HEALTHY", "source_id": source, "revision": 0,
    }  # fmt: skip


def fill_lake(
    root: Path, *, uncovered: set[date] = frozenset(), skip: set[date] = frozenset()
) -> None:
    """창의 봉을 달마다 한 번 커밋 — 날마다 보드 표지(`uncovered` 제외), `skip` 날은 봉도 표지도 없음. 셈하는 날 D 에도
    봉을 하나 둔다(FLAT 저가 1,000 — D 가 창에 들어가면 FLAT 이 신저가가 아니게 된다)."""
    by_month: dict[tuple[int, int], list[dict[str, Any]]] = {}
    markers: dict[tuple[int, int], list[str]] = {}
    for i, day in enumerate(WINDOW):
        if day in skip:
            continue
        key = (day.year, day.month)
        for code, closes in paths().items():
            if closes[i] is not None:
                by_month.setdefault(key, []).append(bar(code, day, closes[i]))
        if day not in uncovered:
            markers.setdefault(key, []).append(
                coverage_marker("D1", day.isoformat(), "krx_openapi", "ALL")
            )
    by_month.setdefault((DAY.year, DAY.month), []).append(
        bar("FLAT", DAY, 2_000, low=1_000, source="other")
    )
    for (year, month), rows in sorted(by_month.items()):
        rows.sort(key=lambda r: (r["instrument_id"], r["ts_ns"], r["revision"]))
        partition = f"market=KR/tf=D1/period={year:04d}-{month:02d}"
        current = stockcore.lake_current_generation(str(root), "bars", partition)
        stockcore.lake_commit_bars(
            str(root), "KR", "D1", f"{year:04d}-{month:02d}-01", rows, writer_id="test.fill",
            source_revisions=["id-scheme:raw", *markers.get((year, month), [])],
            expected_prev=current or 0,
        )  # fmt: skip


def day_quotes() -> list[BoardQuote]:
    """D 의 KOSPI 보드 — 값은 KRX 원문(원). 기준가(종가 - 전일 대비) = 이력의 마지막 종가(REBASE 만 다르다)."""
    n = len(WINDOW)
    last = {code: closes[-1] for code, closes in paths().items()}

    def quote(code: str, high: int, low: int, close: int, base: int | None = None) -> BoardQuote:
        base = last[code] if base is None else base
        return BoardQuote(code, Decimal(high), Decimal(low), Decimal(close), Decimal(close - base))

    return [
        quote("RISING", 1_000 + n + 100, 1_000 + n - 3, 1_000 + n + 50),  # 신고가
        quote("FALLING", 5_000 - n + 3, 5_000 - n - 100, 5_000 - n - 50),  # 신저가
        quote(
            "FLAT", 2_004, 1_990, 1_992
        ),  # 창 저가 1,995 아래 = 신저가(D 당일 봉 1,000 은 보지 않는다)
        quote("SPLIT", 1_600, 1_400, 1_500),  # 가격 불연속 — 세지 않는다
        quote("YOUNG", 7_000, 5_900, 6_900),  # 이력 부족 — 세지 않는다
        quote("REBASE", 4_000, 3_900, 3_950, base=3_000),  # 기준가 ≠ 마지막 종가 — 세지 않는다
    ]


def test_highs_and_lows_count_only_the_whole_prior_52_weeks(tmp_path: Path) -> None:
    root = tmp_path / "canonical"
    fill_lake(root)
    now = ns(datetime(2026, 9, 23, 7, 30, tzinfo=KST))
    report = hl.derive_rows(root, {DAY.isoformat(): day_quotes()}, now)
    by_id = {row["feature_id"]: row for row in report.rows}
    assert set(by_id) == {hl.HIGH_ID, hl.LOW_ID}
    assert by_id[hl.HIGH_ID]["value_raw"] == 1 and by_id[hl.LOW_ID]["value_raw"] == 2
    assert {row["sample_n"] for row in report.rows} == {3}
    assert {row["ts_ns"] for row in report.rows} == {session_open_ns("KR", DAY.isoformat())}
    assert {row["available_at_ns"] for row in report.rows} == {now}
    assert {row["value_kind"] for row in report.rows} == {"QTY"}
    assert any(
        "6종목 중 3종목은 세지 않음" in line and "90% 미만 1" in line and "불연속 1" in line
        and "마지막 종가 1" in line
        for line in report.skipped
    )  # fmt: skip


def test_an_uncovered_window_day_writes_no_row(tmp_path: Path) -> None:
    root = tmp_path / "canonical"
    gap = WINDOW[100]
    fill_lake(root, uncovered={gap})
    report = hl.derive_rows(root, {DAY.isoformat(): day_quotes()}, 1)
    # 값 없음 행도 쓰지 않는다(첫 수신이 자리를 잡아 나중의 값을 막으므로) — 사유만, 다음 실행이 다시 본다.
    assert report.rows == []
    assert any(f"없는 날 1일({gap}~{gap})" in line for line in report.skipped)


def test_a_late_ingest_of_yesterday_is_not_silently_dropped_from_the_window(tmp_path: Path) -> None:
    """어제(09-21) 봉이 아직 lake 에 없다 — 이번 실행이 어제 보드를 받았으니 어제는 거래일이고, 오늘의 창은 비어
    있다. 어제 자신의 창(09-18 까지)은 덮여 있어 어제 행은 쓴다."""
    root = tmp_path / "canonical"
    yesterday = WINDOW[-1]
    fill_lake(root, skip={yesterday})
    quotes = day_quotes()
    report = hl.derive_rows(root, {DAY.isoformat(): quotes, yesterday.isoformat(): quotes}, 1)
    days = {row["ts_ns"] for row in report.rows}
    assert days == {session_open_ns("KR", yesterday.isoformat())}
    assert any(f"{DAY}: 52주 창" in line and "없는 날 1일" in line for line in report.skipped)


def test_what_the_one_bar_per_session_rule_dropped_is_reported_not_silent(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """DAT-6: 커널이 52주 이력을 세션당 봉 하나로 읽으며 버린 것(``("d1_sessions", report)``)은 ``skipped`` 에 수로
    남는다 — 버린 것이 없으면 줄도 없다."""
    report_of = {
        "rule": "d1-session.2026-10-04.1", "split_sessions": 912, "migrated_dropped": 912,
        "agreeing_dropped": 0, "later_dropped": 0, "rows_dropped": 912,
        "unknown": [{"instrument_id": "005930", "day": "2024-01-02", "reason": "x"}],
        "history_split_labels": 0,
    }  # fmt: skip
    events: list[tuple[Any, ...]] = [("skip", "어떤 날"), ("d1_sessions", report_of)]
    monkeypatch.setattr(hl.stockcore, "kr_highs_lows", lambda root, quotes: list(events))
    report = hl.derive_rows(tmp_path, {DAY.isoformat(): day_quotes()}, 1)
    assert report.rows == []
    assert report.skipped[0] == "어떤 날"
    assert len(report.skipped) == 2
    line = report.skipped[1]
    assert "두 라벨 912건" in line and "이관분 버림 912" in line and "행 912" in line
    assert "봉 없음 1(2024-01-02)" in line and "커널" not in line

    clean = dict(report_of, split_sessions=0, migrated_dropped=0, rows_dropped=0, unknown=[])
    events[1] = ("d1_sessions", clean)
    assert hl.derive_rows(tmp_path, {DAY.isoformat(): day_quotes()}, 1).skipped == ["어떤 날"]
    events[1] = ("d1_sessions", dict(clean, history_split_labels=2))
    (line,) = hl.derive_rows(tmp_path, {DAY.isoformat(): day_quotes()}, 1).skipped[1:]
    assert "커널이 본 두 번째 라벨 2" in line


def test_a_lake_that_does_not_reach_back_52_weeks_writes_no_row(tmp_path: Path) -> None:
    root = tmp_path / "canonical"
    fill_lake(root, skip=set(WINDOW[:30]))
    report = hl.derive_rows(root, {DAY.isoformat(): day_quotes()}, 1)
    assert report.rows == [] and any("덮지 않는다" in line for line in report.skipped)


# ── job 배선 ───────────────────────────────────────────────────────────────────


def test_job_counts_highs_and_lows_from_the_bars_root(tmp_path: Path) -> None:
    root = tmp_path / "lake" / "canonical"
    fill_lake(root)
    bas_dd = DAY.strftime("%Y%m%d")
    stocks = [
        {
            "BAS_DD": bas_dd, "MKT_NM": "KOSPI", "ISU_CD": q.symbol, "TDD_OPNPRC": str(q.close),
            "TDD_HGPRC": str(q.high), "TDD_LWPRC": str(q.low), "TDD_CLSPRC": str(q.close),
            "CMPPREVDD_PRC": str(q.change), "ACC_TRDVOL": "10",
        }
        for q in day_quotes()
    ]  # fmt: skip
    options = [
        {"BAS_DD": bas_dd, "PROD_NM": "코스피200 옵션", "RGHT_TP_NM": side,
         "ISU_NM": f"코스피200 {side[0]} 202610 745.0 (정규)", "ACC_TRDVOL": "10"}
        for side in ("CALL", "PUT")
    ]  # fmt: skip

    def handler(request: httpx.Request) -> httpx.Response:
        day = request.url.params["basDd"]
        if day != bas_dd:
            return httpx.Response(200, json={"OutBlock_1": []})
        body = stocks if request.url.path.endswith("stk_bydd_trd") else options
        return httpx.Response(200, json={"OutBlock_1": body})

    code = job.main(
        [
            "--provider", "krx", "--history-sessions", "1", "--bars-root", str(root),
            "--lake-root", str(tmp_path / "lake" / "features"), "--commit", "--no-gc",
        ],
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ={"KRX_OPENAPI_KEY": "k"},
        now_ns=lambda: ns(datetime(2026, 9, 23, 7, 30, tzinfo=KST)),
        sleep=lambda _s: None,
    )  # fmt: skip
    assert code == job.EXIT_OK
    rows = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"), "market=KR/scope=MARKET/period=2026-09"
    )["rows"]
    by_id = {row["feature_id"]: row for row in rows}
    assert by_id[hl.HIGH_ID]["value_raw"] == 1 and by_id[hl.LOW_ID]["value_raw"] == 2
    assert by_id[hl.HIGH_ID]["sample_n"] == 3
    # 같은 응답의 거래량 폭 — 전일 대비가 양수인 종목의 거래량 합(RISING · YOUNG · REBASE).
    assert by_id["kr_breadth_kospi_adv_volume_close"]["value_raw"] == 10 * sum(
        1 for q in day_quotes() if q.change > 0
    )
    # --bars-root 는 krx 전용이다.
    assert (
        job.main(
            ["--provider", "ecos", "--bars-root", str(root), "--lake-root", str(tmp_path / "x")]
        )
        == job.EXIT_PROVIDER
    )
