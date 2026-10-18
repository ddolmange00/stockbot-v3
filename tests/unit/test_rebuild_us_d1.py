"""US D1 이력 재구축(`scripts/ops/rebuild_us_d1.py`, T4.11) — 오프라인(KIS = MockTransport, lake = tmp_path).

고정하는 계약:

* probe 는 KIS 를 **한 번** 부르고, 목표일에 자료가 없으면 종료 6(아무것도 받지 않는다)
* plan 은 최고 revision 이 yfinance 인 키만 세고, 명부 밖·거래소 미정 종목을 따로 둔다
* fetch 는 그 Yahoo 구간만 받고(체결 없음 평봉 포함) 불변 청크 + sha256 으로 남기며, 다시 돌리면 부르지 않는다 —
  두 번째 키가 파일에 없으면 첫 키만 쓴다
* stage 는 별도 lake 에 Yahoo 키 자리 행만 넣는다 · parity 는 같은 커널 뷰로 대조해 분할이 원장에 없는 종목을 실패로 둔다
* commit 은 대조가 CLEAN 이 아니면 ``--only-passed`` 없이 거부하고, 원장 세대가 바뀌면 거부한다 — 실 lake 는 그대로
* (릴리스 휠) commit 은 PASS 종목의 Yahoo 키에 KIS 원가 r1 을 쓰고 r0 는 그대로, FAIL 종목은 손대지 않는다
* confirm 은 알려진 분할로 KIS 수정주가의 뜻을 먼저 확인하고, 확인된 계단만 팩트체크 CSV 후보로 쓴다
"""

from __future__ import annotations

import csv
import importlib.util
import json
import shutil
import sys
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal
from pathlib import Path
from typing import Any

import httpx
import pyarrow.parquet as pq
import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io import d1_rebuild_parity as parity_rule  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.normalize.bars import bars_row, session_open_ns  # noqa: E402
from stockbot_io.normalize.sessions import is_trading_session  # noqa: E402
from stockbot_io.providers.kis import KisQuoteClient, QuoteCredentials  # noqa: E402
from stockbot_io.providers.kis_benchmark_daily import KisBenchmarkDailyProvider  # noqa: E402
from stockbot_io.universe import Benchmark  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "rebuild_us_d1_under_test", _REPO / "scripts" / "ops" / "rebuild_us_d1.py"
)
assert _SPEC is not None and _SPEC.loader is not None
job = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = job
_SPEC.loader.exec_module(job)

US_PATH = "/uapi/overseas-price/v1/quotations/dailyprice"
NOW = int(datetime(2026, 10, 18, 12, 0, tzinfo=UTC).timestamp()) * 10**9
KEY1 = "fictional-app-key-1"
KEY2 = "fictional-app-key-2"
ONE_KEY = {
    "KIS_QUOTE_APP_KEY": KEY1,
    "KIS_QUOTE_APP_SECRET": "fictional-secret-1",
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
TWO_KEYS = {
    **ONE_KEY,
    "KIS_QUOTE_2_APP_KEY": KEY2,
    "KIS_QUOTE_2_APP_SECRET": "fictional-secret-2",
    "KIS_QUOTE_2_ENV": "prod",
    "KIS_QUOTE_2_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
HAS_SNAPSHOT_COMMIT = hasattr(stockcore, "bars_snapshot_commit")


def two_step_commit_snapshot(
    lake_root, market, timeframe, date_iso, rows, revisions, current, id_scheme="raw", *,
    writer_id, extra_markers=(), write=True, **_unused,
):  # fmt: skip
    """`ingest_bars.commit_snapshot` 을 설치된 두 바인딩(`bars_snapshot` 계획 + `lake_commit_bars` 쓰기)으로 — 같은 Rust
    병합 규칙(C0 포함). 이 휠에 `bars_snapshot_commit` 이 없을 때만 쓴다(릴리스 휠은 진짜 경로로 돈다)."""
    snap = ingest_bars.snapshot_for_commit(
        lake_root,
        market,
        timeframe,
        date_iso,
        rows,
        revisions,
        current,
        id_scheme,
        extra_markers=extra_markers,
    )
    commit = None
    if write and snap.expected_prev is not None:
        commit = stockcore.lake_commit_bars(
            str(lake_root), market, timeframe, date_iso, snap.rows, writer_id=writer_id,
            source_revisions=snap.source_revisions, expected_prev=snap.expected_prev,
        )  # fmt: skip
    return ingest_bars.SnapshotCommit(
        partition_rows=len(snap.rows), source_revisions=snap.source_revisions,
        carried_pit_rows=snap.carried_pit_rows, added_rows=snap.added_rows, expected_prev=snap.expected_prev,
        revised=snap.revised, no_trade_conflicts=snap.no_trade_conflicts, commit=commit,
    )  # fmt: skip


def sessions_between(start: date, end: date) -> list[date]:
    out = []
    day = start
    while day <= end:
        if day.weekday() < 5 and is_trading_session("US", day.isoformat()):
            out.append(day)
        day += timedelta(days=1)
    return out


DAYS = sessions_between(date(2024, 3, 1), date(2024, 4, 30))
MAY = sessions_between(date(2024, 5, 1), date(2024, 5, 31))
SPLIT = date(2024, 3, 15)  # BBB 2:1 — Yahoo 는 조정했고 원장에는 없다
NO_TRADE = date(2024, 4, 10)  # AAA — KIS 는 체결 없음 평봉
OLD = sessions_between(date(2016, 7, 1), date(2016, 9, 6))
NVDA_DAYS = sessions_between(date(2024, 5, 20), date(2024, 6, 21))
NVDA_EX = date(2024, 6, 10)


def base(symbol: str, day: date) -> Decimal:
    return Decimal(50 + (sum(map(ord, symbol)) + day.toordinal()) % 20) + Decimal("0.25")


def kis_raw(symbol: str, day: date) -> Decimal:
    if symbol == "BBB" and day < SPLIT:
        return base(symbol, day) * 2
    if symbol == "NVDA" and day < NVDA_EX:
        return base(symbol, day) * 10
    return base(symbol, day)


def kis_adjusted(symbol: str, day: date) -> Decimal:
    return base(symbol, day)


def kis_row(symbol: str, day: date, modp: str) -> dict[str, str]:
    close = kis_raw(symbol, day) if modp == "0" else kis_adjusted(symbol, day)
    if symbol == "AAA" and day == NO_TRADE:
        flat = f"{base(symbol, day - timedelta(days=1)):.4f}"
        return {"xymd": day.strftime("%Y%m%d"), "clos": flat, "open": flat, "high": flat, "low": flat,
                "tvol": "0", "tamt": "0"}  # fmt: skip
    return {
        "xymd": day.strftime("%Y%m%d"),
        "clos": f"{close:.4f}",
        "open": f"{close:.4f}",
        "high": f"{close + 1:.4f}",
        "low": f"{close - 1:.4f}",
        "tvol": "1000",
        "tamt": "50000",
    }


LISTING = {"AAA": DAYS + MAY, "BBB": DAYS, "AAPL": OLD, "NVDA": NVDA_DAYS}
EXCD = {"AAA": "NAS", "BBB": "NYS", "AAPL": "NAS", "NVDA": "NAS"}


@dataclass
class Seen:
    symbol: str
    bymd: str
    modp: str
    appkey: str


def kis_client(seen: list[Seen]) -> httpx.Client:
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(
                200, json={"access_token": "fictional-token", "expires_in": 86_400}
            )
        if request.url.path != US_PATH:
            return httpx.Response(404, json={})
        params = request.url.params
        symbol = params["SYMB"]
        seen.append(Seen(symbol, params["BYMD"], params["MODP"], request.headers.get("appkey", "")))
        end = datetime.strptime(params["BYMD"], "%Y%m%d").date()
        days = sorted((d for d in LISTING.get(symbol, []) if d <= end), reverse=True)[:100]
        return httpx.Response(
            200,
            json={
                "rt_cd": "0",
                "output1": {
                    "rsym": f"D{EXCD.get(symbol, 'NAS')}{symbol}",
                    "zdiv": "4",
                    "nrec": str(len(days)),
                },
                "output2": [kis_row(symbol, d, params["MODP"]) for d in days],
            },
        )

    return httpx.Client(transport=httpx.MockTransport(handler))


def yahoo_row(symbol: str, day: date) -> dict[str, Any]:
    close = base(symbol, day)
    return bars_row(
        instrument_id=symbol,
        market="US",
        ts_ns=session_open_ns("US", day.isoformat()),
        prices={"open": close, "high": close + 1, "low": close - 1, "close": close},
        volume=1000,
        turnover=None,
        pit_available_at_ns=NOW - 40 * 86_400 * 10**9,
        quality="DEGRADED",
        source_id=parity_rule.YAHOO_SOURCE,
    )


def seed_live(lake: Path) -> None:
    for month in ("2024-03", "2024-04"):
        rows = [
            yahoo_row(s, d)
            for s in ("AAA", "BBB", "DDD", "ZZZ")
            for d in DAYS
            if d.isoformat()[:7] == month
        ]
        stockcore.lake_commit_bars(
            str(lake), "US", "D1", f"{month}-01", rows, writer_id="test.migrate",
            source_revisions=["legacy-chart-series:yf-test", "id-scheme:raw"], expected_prev=0,
        )  # fmt: skip
    may = [
        bars_row(
            instrument_id="AAA",
            market="US",
            ts_ns=session_open_ns("US", d.isoformat()),
            prices={k: base("AAA", d) for k in ("open", "high", "low", "close")},
            volume=1000,
            turnover=Decimal("50000"),
            pit_available_at_ns=NOW - 10 * 86_400 * 10**9,
            quality="HEALTHY",
            source_id="kis_overseas_dailyprice",
        )
        for d in MAY
    ]
    stockcore.lake_commit_bars(
        str(lake), "US", "D1", "2024-05-01", may, writer_id="test.kis",
        source_revisions=["kis:test", "id-scheme:raw"], expected_prev=0,
    )  # fmt: skip


def roster(path: Path) -> Path:
    path.write_text(
        json.dumps(
            {
                "schema_version": "us_universe_master.v1",
                "source_date": "20261017",
                "symbols": [
                    {"symbol": "AAA", "exchange": "NASDAQ", "name": "AAA"},
                    {"symbol": "BBB", "exchange": "NYSE", "name": "BBB"},
                    {"symbol": "DDD", "exchange": "ARCA", "name": "DDD"},
                ],
            }
        ),
        encoding="utf-8",
    )
    return path


class World:
    def __init__(self, root: Path) -> None:
        self.root = root
        self.lake = root / "lake" / "canonical"
        self.state = root / "state"
        self.state.mkdir(parents=True, exist_ok=True)
        roster(self.state / "us_universe_master.json")
        seed_live(self.lake)
        self.seen: list[Seen] = []
        self.clock = NOW

    def now(self) -> int:
        self.clock += 1_000_000
        return self.clock

    def run(self, phase: str, *extra: str, environ: dict[str, str] | None = None) -> int:
        argv = ["--phase", phase, "--lake-root", str(self.lake), "--state-dir", str(self.state),
                "--pause-seconds", "0", "--no-gc", *extra]  # fmt: skip
        with kis_client(self.seen) as client:
            return job.main(
                argv, client=client, now_ns=self.now, environ=environ if environ is not None else ONE_KEY,
                sleep=lambda _s: None, memory=lambda: 64.0,
            )  # fmt: skip

    @property
    def work(self) -> Path:
        return self.state / "us_d1_rebuild"

    def live_generations(self) -> dict[str, str]:
        base_dir = self.lake / "bars" / "market=US" / "tf=D1"
        return {p.name: (p / "CURRENT").read_text() for p in base_dir.iterdir()}

    def parity_dir(self) -> Path:
        return sorted(
            p for p in (self.work / "parity").iterdir() if (p / "summary.json").is_file()
        )[-1]


@pytest.fixture(scope="module")
def world(tmp_path_factory: pytest.TempPathFactory) -> World:
    w = World(tmp_path_factory.mktemp("rebuild"))
    assert w.run("probe") == job.EXIT_OK
    assert w.run("plan") == job.EXIT_OK
    assert w.run("fetch", "--key-slot", "1", "--key-slot", "2", environ=TWO_KEYS) == job.EXIT_OK
    assert w.run("stage") == job.EXIT_OK
    assert w.run("parity") == job.EXIT_OK
    return w


def test_probe_is_one_call_and_stops_on_short_depth(tmp_path: Path) -> None:
    w = World(tmp_path)
    assert w.run("probe") == job.EXIT_OK
    assert [(s.symbol, s.bymd, s.modp) for s in w.seen] == [("AAPL", "20160906", "0")]
    doc = json.loads((w.work / "probe.json").read_text(encoding="utf-8"))
    assert doc["verdict"] == "DEPTH_OK" and doc["newest"] == "2016-09-06"
    w.seen.clear()
    assert w.run("probe", "--depth-from", "2010-01-04") == job.EXIT_DEPTH_SHORT
    assert len(w.seen) == 1
    assert (
        json.loads((w.work / "probe.json").read_text(encoding="utf-8"))["verdict"] == "DEPTH_SHORT"
    )


def test_plan_counts_yahoo_top_keys_by_group(world: World) -> None:
    plan = json.loads((world.work / "plan.json").read_text(encoding="utf-8"))
    inst = plan["instruments"]
    assert inst["AAA"] == {"first": DAYS[0].isoformat(), "last": DAYS[-1].isoformat(), "keys": len(DAYS),
                           "excd": "NAS", "group": "supported", "reason": None}  # fmt: skip
    assert inst["BBB"]["group"] == "supported" and inst["BBB"]["excd"] == "NYS"
    assert inst["DDD"]["group"] == "unsupported"
    assert inst["ZZZ"]["group"] == "not_in_roster"
    assert plan["yahoo_keys"] == 4 * len(DAYS)  # 05 월 KIS 원가 행은 세지 않는다


def test_fetch_takes_only_the_yahoo_span_and_a_rerun_calls_nothing(world: World) -> None:
    calls = [s for s in world.seen if s.symbol in ("AAA", "BBB")]
    assert {s.symbol for s in calls} == {"AAA", "BBB"}  # 명부 밖·거래소 미정은 부르지 않는다
    assert {s.bymd for s in calls} == {
        DAYS[-1].strftime("%Y%m%d")
    }  # Yahoo 끝 날부터, 한 쪽(100 행)에 다 든다
    assert {s.appkey for s in calls} <= {KEY1, KEY2}
    chunks = json.loads((world.work / "fetch" / "chunks.json").read_text(encoding="utf-8"))[
        "chunks"
    ]
    rows = [r for c in chunks for r in pq.read_table(world.work / "fetch" / c["file"]).to_pylist()]
    aaa = [r for r in rows if r["instrument_id"] == "AAA"]
    assert len(aaa) == len(DAYS)  # 05 월(이미 원가)은 받지 않는다
    flat = [r for r in aaa if r["volume"] == 0]
    assert [job.ny_day(r["ts_ns"]) for r in flat] == [NO_TRADE.isoformat()]
    assert all(r["page"].startswith("kis_overseas_dailyprice:") for r in rows)
    before = len(world.seen)
    assert world.run("fetch") == job.EXIT_OK
    assert len(world.seen) == before


def test_fetch_uses_slot_one_alone_when_slot_two_is_not_in_the_file(tmp_path: Path) -> None:
    w = World(tmp_path)
    assert w.run("plan") == job.EXIT_OK
    assert w.run("fetch", "--key-slot", "1", "--key-slot", "2", "--symbols", "AAA") == job.EXIT_OK
    assert {s.appkey for s in w.seen} == {KEY1}
    log = next((w.state / "logs" / "rebuild_us_d1").iterdir()).read_text(encoding="utf-8")
    assert "키 슬롯 2" in log and "fictional" not in log  # 값은 로그에 없다


def test_stage_holds_only_rows_on_yahoo_keys(world: World) -> None:
    stages = [p for p in (world.work / "stage").iterdir() if (p / "STAGE.json").is_file()]
    assert len(stages) == 1
    doc = json.loads((stages[0] / "STAGE.json").read_text(encoding="utf-8"))
    assert doc["counts"]["rows"] == 2 * len(DAYS) and doc["counts"]["no_trade_rows"] == 1
    out = stockcore.lake_read_bars(str(stages[0] / "canonical"), "US", "D1", "2024-03-01")
    assert {r["instrument_id"] for r in out["rows"]} == {"AAA", "BBB"}
    assert {r["source_id"] for r in out["rows"]} == {"kis_overseas_dailyprice"}
    assert world.run("stage") == job.EXIT_OK  # 같은 청크 = 같은 stage


def test_parity_fails_the_split_the_ledger_lacks_and_passes_the_clean_lane(world: World) -> None:
    out = world.parity_dir()
    summary = json.loads((out / "summary.json").read_text(encoding="utf-8"))
    lanes = {r["instrument_id"]: r for r in pq.read_table(out / "lanes.parquet").to_pylist()}
    assert lanes["AAA"]["verdict"] == parity_rule.PASS, lanes["AAA"]["reasons"]
    assert lanes["AAA"]["no_trade_covered"] == 1 and lanes["AAA"]["missing"] == 0
    assert lanes["AAA"]["gained_bars"] == 0 and lanes["AAA"]["tol_median"] < 0.003
    assert lanes["AAA"]["seam_day"] == MAY[0].strftime("%Y%m%d")
    assert lanes["AAA"]["turnover_gained"] == len(DAYS) - 1
    assert lanes["BBB"]["verdict"] == parity_rule.FAIL
    steps = [
        s for s in pq.read_table(out / "steps.parquet").to_pylist() if s["instrument_id"] == "BBB"
    ]
    assert [(s["cls"], s["day"], s["hint_num"], s["hint_den"]) for s in steps] == [
        (parity_rule.LEDGER_GAP, SPLIT.strftime("%Y%m%d"), 2, 1)
    ]
    assert summary["clean"] is False and summary["rule"] == parity_rule.PARITY_RULE
    assert summary["verdicts"][parity_rule.PASS] == 1 and summary["verdicts"][parity_rule.FAIL] == 1


def test_commit_refuses_without_only_passed_and_on_a_ledger_change(world: World) -> None:
    before = world.live_generations()
    assert world.run("commit") == job.EXIT_USAGE  # CLEAN 이 아니다
    fake = world.lake / "corporate_actions" / "market=US" / "period=2024"
    fake.mkdir(parents=True)
    (fake / "CURRENT").write_text("1")
    try:
        assert (
            world.run("commit", "--only-passed") == job.EXIT_USAGE
        )  # 원장 세대가 대조 뒤 바뀌었다
    finally:
        shutil.rmtree(world.lake / "corporate_actions")
    assert world.live_generations() == before


def test_plan_month_rows_missing_and_coverage() -> None:
    ts = [session_open_ns("US", d.isoformat()) for d in DAYS[:3]]
    stage_rows = [
        {**yahoo_row("AAA", DAYS[0]), "source_id": "kis_overseas_dailyprice"},
        {**yahoo_row("AAA", DAYS[2]), "source_id": "kis_overseas_dailyprice"},
        {**yahoo_row("BBB", DAYS[0]), "source_id": "kis_overseas_dailyprice"},
    ]
    live = {("AAA", ts[0]): parity_rule.YAHOO_SOURCE, ("AAA", ts[1]): parity_rule.YAHOO_SOURCE,
            ("AAA", ts[2]): "tiingo_eod", ("BBB", ts[0]): parity_rule.YAHOO_SOURCE}  # fmt: skip
    spans = {"AAA": (DAYS[0].isoformat(), DAYS[2].isoformat())}
    planned = job.plan_month(stage_rows, ["id-scheme:raw", "kis:p1"], live, spans)
    assert [r["ts_ns"] for r in planned.rows] == [
        ts[0]
    ]  # BBB 는 PASS 가 아니고, ts[2] 는 이제 tiingo
    assert planned.changed_since_parity == 1
    assert planned.missing == 1
    assert f"bar-status:D1:{DAYS[1].isoformat()}:MISSING:AAA" in planned.markers
    assert sum(m.startswith("coverage:D1:") for m in planned.markers) == 2
    assert planned.pages == ["kis:p1"]
    assert set(planned.rows[0]) == set(job.BARS_COLUMNS)


def test_commit_writes_pass_lanes_over_the_yahoo_rows(
    world: World, monkeypatch: pytest.MonkeyPatch
) -> None:
    if not HAS_SNAPSHOT_COMMIT:
        monkeypatch.setattr(job.ingest_bars, "commit_snapshot", two_step_commit_snapshot)
    before = world.live_generations()
    assert world.run("commit", "--only-passed", "--dry-run") == job.EXIT_OK
    assert world.live_generations() == before
    assert world.run("commit", "--only-passed") == job.EXIT_OK
    march = stockcore.lake_read_bars(str(world.lake), "US", "D1", "2024-03-01")
    aaa = [r for r in march["rows"] if r["instrument_id"] == "AAA"]
    assert {(r["source_id"], r["revision"]) for r in aaa} == {
        (parity_rule.YAHOO_SOURCE, 0),
        ("kis_overseas_dailyprice", 1),
    }
    bbb = [r for r in march["rows"] if r["instrument_id"] == "BBB"]
    assert {r["source_id"] for r in bbb} == {parity_rule.YAHOO_SOURCE}  # FAIL 은 그대로
    assert any(":dailyprice-rebuild-digest:" in line for line in march["source_revisions"])
    # 독자가 읽는 것(d1_session + 최고 revision): AAA 는 KIS 원가, KIS 가 체결 없음이라 한 날은 봉이 아니다.
    read = stockcore.bars_daily_panel(
        str(world.lake),
        "US",
        DAYS[0].isoformat(),
        DAYS[-1].isoformat(),
        symbols=["AAA", "BBB"],
        known_at_ns=world.clock,
    )
    assert set(read["bars"]["AAA"]["source"]) == {"kis_overseas_dailyprice"}
    assert NO_TRADE.strftime("%Y%m%d") not in read["bars"]["AAA"]["days"]
    assert ("AAA", NO_TRADE.isoformat()) in {tuple(x) for x in read["d1_sessions"]["no_trade"]}
    assert set(read["bars"]["BBB"]["source"]) == {parity_rule.YAHOO_SOURCE}
    # 그 전 시각의 독자는 여전히 Yahoo 를 읽는다(PIT).
    old = stockcore.bars_daily_panel(
        str(world.lake),
        "US",
        DAYS[0].isoformat(),
        DAYS[-1].isoformat(),
        symbols=["AAA"],
        known_at_ns=NOW - 86_400 * 10**9,
    )
    assert set(old["bars"]["AAA"]["source"]) == {parity_rule.YAHOO_SOURCE}
    after = world.live_generations()
    assert world.run("commit", "--only-passed") == job.EXIT_OK  # 끝난 달은 다시 쓰지 않는다
    assert world.live_generations() == after


def test_confirm_checks_the_known_split_then_writes_the_candidate(world: World) -> None:
    world.seen.clear()
    assert world.run("confirm") == job.EXIT_OK
    assert [s.symbol for s in world.seen if s.modp == "1"] == ["NVDA", "BBB"]
    out = world.work / "confirm" / world.parity_dir().name
    with open(out / "split_candidates.csv", encoding="utf-8", newline="") as handle:
        rows = list(csv.DictReader(handle))
    assert [
        (r["ticker"], r["action_kind"], r["ex_date"], r["ratio_num"], r["ratio_den"], r["quality"])
        for r in rows
    ] == [("BBB", "SPLIT", SPLIT.isoformat(), "2", "1", "DEGRADED")]
    assert rows[0]["checked_at_utc"].endswith("Z")


def test_copy_current_takes_only_the_current_generation(tmp_path: Path) -> None:
    src = tmp_path / "src"
    part = src / "corporate_actions" / "market=US" / "period=2020"
    for gen in (1, 2):
        (part / f"gen-{gen}").mkdir(parents=True)
        (part / f"gen-{gen}" / "part-0000.parquet").write_bytes(b"g%d" % gen)
        (part / "_manifests").mkdir(exist_ok=True)
        (part / "_manifests" / f"gen-{gen:010d}.json").write_text("{}")
    (part / "CURRENT").write_text("2")
    dst = tmp_path / "dst"
    assert job.copy_current(src, dst, "corporate_actions") == {
        "corporate_actions/market=US/period=2020": 2
    }
    copied = dst / "corporate_actions" / "market=US" / "period=2020"
    assert sorted(p.name for p in copied.iterdir()) == ["CURRENT", "_manifests", "gen-2"]
    assert (copied / "gen-2" / "part-0000.parquet").read_bytes() == b"g2"
    assert job.copy_current(src, dst, "break_verdicts") == {}


def test_provider_fetch_range_walks_back_to_the_start_and_keeps_no_trade(tmp_path: Path) -> None:
    seen: list[Seen] = []
    with kis_client(seen) as client:
        kis = KisQuoteClient(
            QuoteCredentials.from_env(ONE_KEY),
            client,
            token_cache_dir=tmp_path,
            sleep=lambda _s: None,
        )
        provider = KisBenchmarkDailyProvider(
            kis, Benchmark(market="US", instrument_id="AAA", source="kis_overseas_dailyprice", kis_index_code=None,
                           kis_excd="NAS"),
        )  # fmt: skip
        raw = provider.fetch_range(DAYS[0].isoformat(), MAY[-1].isoformat())
        history = provider.normalize_history(raw, 10**6, keep_no_trade=True)
        adjusted = provider.fetch_range(
            DAYS[0].isoformat(), DAYS[5].isoformat(), modp="1", max_pages=1
        )
    assert len(raw.payloads) == 1  # 63 행 < 100 = 이력의 끝
    assert NO_TRADE.isoformat() in history.no_trade_rows
    assert history.no_trade_rows[NO_TRADE.isoformat()]["volume"] == 0
    assert NO_TRADE.isoformat() in history.skipped_zero_days  # 기존 호출자의 뜻은 그대로
    assert len(history.rows) == len(DAYS) + len(MAY) - 1
    assert adjusted.payloads[0].endpoint.endswith(":MODP1")
    assert [s.modp for s in seen] == ["0", "1"]
