"""국장 투자자별 수급 → ``investor_flows``(`scripts/ops/ingest_investor_flows.py`, DAT-29) — 오프라인.

고정하는 계약:

* 원 응답 행 → 15군 × {매수·매도 수량(원주), 매수·매도·순매수 금액(**원** = 백만원 × 10⁶)}, 빈 칸 = None(0 아님),
  외국인 등록·비등록은 bidp = 매수 · askp = 매도
* 그날 거래가 없는 행(거래량 0 · 모든 군 0)은 세션이 아니다 · 창(정산된 최근 거래일) 밖의 행은 쓰지 않는다
* 정기 수집 = 마지막 정산 세션에 체결이 있는 6자 티커만, 1종목 1콜(기준일 = 그 세션) · 같은 값 재관측 = 행 없음,
  다른 값 = 다음 revision(``supersedes``) · 한 종목 실패는 종료코드 4(나머지는 커밋)
* 반입 = part Parquet 을 ``BACKFILL`` 로, 두 작업자가 겹쳐 받은 (종목, 세션)은 한 번만

lake 를 끝까지 지나는 시험은 설치된 ``stockcore`` 가 ``investor_flows`` 를 알 때만 돈다(fd32a07b 뒤 휠).
"""

from __future__ import annotations

import importlib.util
import sys
from datetime import UTC, date, datetime, timedelta, timezone
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.jobs import _open_commit  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "ingest_investor_flows_under_test", _REPO / "scripts" / "ops" / "ingest_investor_flows.py"
)
assert _SPEC is not None and _SPEC.loader is not None
job = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = job
_SPEC.loader.exec_module(job)

KST = timezone(timedelta(hours=9))
DAYS = [date(2026, 9, 28), date(2026, 9, 29), date(2026, 9, 30), date(2026, 10, 1), date(2026, 10, 2)]
#: 2026-10-02 18:40 KST — 10-02 은 정산(마감 + 150분)이 지났다.
NOW = int(datetime(2026, 10, 2, 18, 40, tzinfo=KST).timestamp()) * 10**9


def close_ns(day: date) -> int:
    return int(datetime(day.year, day.month, day.day, 6, 30, tzinfo=UTC).timestamp()) * 10**9


def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
    assert market == "KR"
    return [(d, close_ns(d)) for d in DAYS if start <= d <= end]


def kis_row(day: str, **over) -> dict:
    """원 응답 행 — 외국인 10,000주 매수 · 6,000주 매도(52 · 31 백만원, 순 21), 기관 1,000/400(5/3, 순 3)."""
    row = {k: "0" for keys in job.GROUPS.values() for k in keys}
    row.update({
        "stck_bsop_date": day, "acml_vol": "17400",
        "frgn_shnu_vol": "10000", "frgn_seln_vol": "6000",
        "frgn_shnu_tr_pbmn": "52", "frgn_seln_tr_pbmn": "31", "frgn_ntby_tr_pbmn": "21",
        "frgn_reg_bidp_qty": "9000", "frgn_reg_askp_qty": "6000",
        "frgn_reg_bidp_pbmn": "47", "frgn_reg_askp_pbmn": "31", "frgn_reg_ntby_pbmn": "16",
        "orgn_shnu_vol": "1000", "orgn_seln_vol": "400",
        "orgn_shnu_tr_pbmn": "5", "orgn_seln_tr_pbmn": "3", "orgn_ntby_tr_pbmn": "3",
        "prsn_shnu_vol": "6400", "prsn_seln_vol": "11000",
        "prsn_shnu_tr_pbmn": "33", "prsn_seln_tr_pbmn": "56", "prsn_ntby_tr_pbmn": "-23",
        "fund_shnu_tr_pbmn": "",  # 원천이 비운 칸
    })
    row.update(over)
    return row


@pytest.fixture(autouse=True)
def month_partition(monkeypatch):
    """휠이 아직 ``investor_flows`` 를 모를 때도 경로 규칙(월)을 같은 모양으로."""
    monkeypatch.setattr(job, "partition_of", lambda iso: f"market=KR/period={iso[:7]}")


def test_a_row_is_shares_and_krw_by_group_blank_stays_blank() -> None:
    row = job.flow_row("005930", kis_row("20261002"), session_iso="2026-10-02", close_ns=1, available_ns=2,
                       acquisition="DAILY", source_revision="r")
    assert (row["foreign_buy_qty"], row["foreign_sell_qty"]) == (10_000, 6_000)
    assert (row["foreign_buy_value"], row["foreign_net_value"]) == (52_000_000, 21_000_000)
    assert (row["foreign_registered_buy_qty"], row["foreign_registered_sell_qty"]) == (9_000, 6_000)
    assert row["individual_net_value"] == -23_000_000
    assert row["pension_buy_value"] is None, "a blank source field is NULL, never 0"
    assert row["pension_buy_qty"] == 0
    assert (row["source_value_unit"], row["acquisition"], row["id_scheme"]) == ("KRW_MILLION", "DAILY", "TICKER")
    assert "foreign_net_qty" not in row, "net shares are derived (buy - sell), not stored"


def test_only_traded_sessions_inside_the_window_are_kept() -> None:
    out = job.Collected()
    closes = {d.isoformat(): close_ns(d) for d in DAYS}
    dead = {k: "0" for keys in job.GROUPS.values() for k in keys}
    job.collect("005930", [kis_row("20261002"), kis_row("20260925"), {**dead, "stck_bsop_date": "20261001",
                                                                         "acml_vol": "0"}],
                closes=closes, available_ns=5, acquisition="DAILY", source_revision="r", out=out)
    rows = [r for rs in out.rows.values() for r in rs]
    assert [r["session_date"] for r in rows] == ["2026-10-02"]
    assert (out.outside, out.no_trade) == (1, 1)


def test_merge_reobserves_same_values_and_revises_changed_ones() -> None:
    def row(available: int, sell: int) -> dict:
        r = job.flow_row("005930", kis_row("20261002", frgn_seln_vol=str(sell)), session_iso="2026-10-02",
                         close_ns=1, available_ns=available, acquisition="DAILY", source_revision="r")
        r.pop(job.REV_KEY)
        return r

    merged, added, _ = _open_commit.merge_investor_flow_rows([], [row(10, 6000)])
    assert [r["flow_id"] for r in added] == ["kis:KR:005930:2026-10-02:0"]
    _, again, notes = _open_commit.merge_investor_flow_rows(merged, [row(20, 6000)])
    assert again == [] and "재관측" in notes[0]
    _, revised, _ = _open_commit.merge_investor_flow_rows(merged, [row(30, 6100)])
    assert [(r["revision"], r["supersedes"]) for r in revised] == [(1, "kis:KR:005930:2026-10-02:0")]


class FakeClient:
    def __init__(self, fail: set[str] = frozenset()) -> None:
        self.calls: list[tuple[str, str]] = []
        self.fail = fail

    def get(self, path, tr, params):
        assert tr == "FHPTJ04160001"
        self.calls.append((params["FID_INPUT_ISCD"], params["FID_INPUT_DATE_1"]))
        if params["FID_INPUT_ISCD"] in self.fail:
            raise RuntimeError("EGW00201")
        return {"output2": [kis_row("20261002"), kis_row("20261001"), {}]}


def run_daily(tmp_path: Path, monkeypatch, client: FakeClient) -> tuple[int, list]:
    committed: list = []

    def fake_commit(lake_root, dataset, partition, rows, **kw):
        assert dataset == "investor_flows"
        _merged, added, notes = _open_commit.merge_investor_flow_rows([], _open_commit.split_lineage(rows)[0])
        committed.append((partition, added))
        return _open_commit.PartitionOutcome(dataset, partition, len(rows), added=added, notes=notes)

    monkeypatch.setattr(job, "commit_partition", fake_commit)
    monkeypatch.setattr(job, "traded_tickers",
                        lambda root, window, known: (DAYS[-2], ["000660", "005930", "0220W0"]))
    clock = iter(range(NOW, NOW + 10**12, 10**6))
    code = job.main(["--lake-root", str(tmp_path / "lake"), "--state-dir", str(tmp_path / "state"),
                     "--sessions", "5", "--no-gc"],
                    client=client, now_ns=lambda: next(clock), sessions=calendar, sleep=lambda s: None)
    return code, committed


def test_daily_calls_each_traded_ticker_once_at_the_last_settled_session(tmp_path: Path, monkeypatch) -> None:
    client = FakeClient()
    code, committed = run_daily(tmp_path, monkeypatch, client)
    assert code == 0
    assert client.calls == [(t, "20261002") for t in ("000660", "005930", "0220W0")]
    partitions = {p for p, _ in committed}
    assert partitions == {"market=KR/period=2026-10"}
    added = committed[0][1]
    assert sorted({r["instrument_id"] for r in added}) == ["000660", "005930", "0220W0"]
    assert all(r["occurred_at_ns"] == close_ns(date.fromisoformat(r["session_date"])) for r in added)
    assert all(r["ingested_at_ns"] >= r["available_at_ns"] > r["occurred_at_ns"] for r in added)


def test_at_1840_the_tickers_come_from_yesterdays_board_and_todays_flows_are_written(
    tmp_path: Path, monkeypatch
) -> None:
    """18:40 KST 10-02: 10-02 의 KRX 보드는 다음 날 아침에야 들어온다 — lake 의 최신 일봉 = 10-01(S-1), 10-02 엔
    지수 한 줄만. 대상 = 10-01 체결 종목, 수급 호출의 기준일 = 10-02, 쓰인 행에 10-02(S)가 있다."""
    board = [f"{i:06d}" for i in range(1, 151)]

    def panel(root, market, start, end, *, symbols=None, known_at_ns=None):
        bars = {t: {"days": ["20260930", "20261001"], "volume": [100, 100], "turnover": [1, 1]} for t in board}
        bars["KOSPI0"] = {"days": ["20261002"], "volume": [1], "turnover": [1]}  # not a ticker
        bars["000777"] = {"days": ["20261002"], "volume": [5], "turnover": [1]}  # one stray bar of S
        return {"bars": bars}

    monkeypatch.setattr(stockcore, "bars_daily_panel", panel)
    picked = job.traded_tickers(tmp_path, DAYS, NOW)
    assert picked == (date(2026, 10, 1), board), "S has 1 ticker, not a board; S-1 has 150"

    client = FakeClient()
    committed: list = []
    monkeypatch.setattr(job, "commit_partition", lambda root, ds, p, rows, **kw: committed.append((p, rows))
                        or _open_commit.PartitionOutcome(ds, p, len(rows), added=rows))
    clock = iter(range(NOW, NOW + 10**12, 10**6))
    code = job.main(["--lake-root", str(tmp_path / "lake"), "--state-dir", str(tmp_path / "state"),
                     "--sessions", "5", "--max-symbols", "3", "--no-gc"],
                    client=client, now_ns=lambda: next(clock), sessions=calendar, sleep=lambda s: None)
    assert code == 0
    assert {d for _, d in client.calls} == {"20261002"}, "the call asks for today's settled session"
    written = {(r["instrument_id"], r["session_date"]) for _, rows in committed for r in rows}
    assert ("000001", "2026-10-02") in written and ("000001", "2026-10-01") in written


def test_no_board_in_the_lookback_is_a_lake_problem_not_a_silent_empty_day(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setattr(stockcore, "bars_daily_panel", lambda *a, **k: {"bars": {}})
    clock = iter(range(NOW, NOW + 10**12, 10**6))
    code = job.main(["--lake-root", str(tmp_path / "lake"), "--state-dir", str(tmp_path / "state"),
                     "--sessions", "5", "--no-gc"],
                    client=FakeClient(), now_ns=lambda: next(clock), sessions=calendar, sleep=lambda s: None)
    assert code == job.EXIT_LAKE


def test_one_failing_ticker_is_partial_and_the_rest_commit(tmp_path: Path, monkeypatch) -> None:
    code, committed = run_daily(tmp_path, monkeypatch, FakeClient(fail={"005930"}))
    assert code == job.EXIT_PARTIAL
    assert sorted({r["instrument_id"] for _, added in committed for r in added}) == ["000660", "0220W0"]


def test_import_reads_backfill_parts_once_per_session(tmp_path: Path, monkeypatch) -> None:
    pa = pytest.importorskip("pyarrow")
    pq = pytest.importorskip("pyarrow.parquet")
    src = tmp_path / "kr-flow-history"
    src.mkdir()

    def part(name: str, rows: list[dict]) -> None:
        cols = {k: [] for k in ["instrument", "stck_bsop_date", "acml_vol",
                                *(k for keys in job.GROUPS.values() for k in keys)]}
        for r in rows:
            for k in cols:
                v = r.get(k)
                cols[k].append(None if v in (None, "") else (str(v) if k == "instrument" else
                                                            int(v) if k == "stck_bsop_date" else float(v)))
        pq.write_table(pa.table(cols), src / name)

    part("shard0-part0000.parquet", [{**kis_row("20261002"), "instrument": "005930"},
                                     {**kis_row("20260930"), "instrument": "005930"}])
    # The reverse worker fetched the same name too.
    part("shard0r-part0000.parquet", [{**kis_row("20261002"), "instrument": "005930"}])
    committed: list = []
    monkeypatch.setattr(job, "commit_partition", lambda root, ds, p, rows, **kw: committed.append((p, rows))
                        or _open_commit.PartitionOutcome(ds, p, len(rows), added=rows))
    clock = iter(range(NOW, NOW + 10**12, 10**6))
    code = job.main(["--lake-root", str(tmp_path / "lake"), "--state-dir", str(tmp_path / "state"),
                     "--import-backfill", str(src), "--no-gc"],
                    now_ns=lambda: next(clock), sessions=calendar, sleep=lambda s: None)
    assert code == 0
    rows = [r for _, rs in committed for r in rs]
    assert sorted((r["instrument_id"], r["session_date"]) for r in rows) == [("005930", "2026-09-30"),
                                                                              ("005930", "2026-10-02")]
    assert {r["acquisition"] for r in rows} == {"BACKFILL"}
    assert all(r["foreign_buy_value"] == 52_000_000 for r in rows)
    assert {p for p, _ in committed} == {"market=KR/period=2026-09", "market=KR/period=2026-10"}


def _wheel_knows_investor_flows() -> bool:
    try:
        stockcore.canonical_partition("investor_flows", "2026-10-02", market="KR")
    except Exception:
        return False
    return True


@pytest.mark.skipif(not _wheel_knows_investor_flows(), reason="stockcore wheel before fd32a07b")
def test_through_the_lake(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setattr(job, "partition_of", lambda iso: stockcore.canonical_partition(
        "investor_flows", iso, market="KR"))
    monkeypatch.setattr(job, "traded_tickers", lambda root, window, known: (DAYS[-2], ["005930"]))
    clock = iter(range(NOW, NOW + 10**12, 10**6))
    args = ["--lake-root", str(tmp_path / "lake"), "--state-dir", str(tmp_path / "state"), "--sessions", "5",
            "--no-gc"]
    assert job.main(args, client=FakeClient(), now_ns=lambda: next(clock), sessions=calendar,
                    sleep=lambda s: None) == 0
    read = stockcore.lake_read_rows(str(tmp_path / "lake"), "investor_flows", "market=KR/period=2026-10")
    assert len(read["rows"]) == 2
    # The same collection again is a re-observation: no new generation.
    assert job.main(args, client=FakeClient(), now_ns=lambda: next(clock), sessions=calendar,
                    sleep=lambda s: None) == 0
    again = stockcore.lake_read_rows(str(tmp_path / "lake"), "investor_flows", "market=KR/period=2026-10")
    assert again["generation"] == read["generation"]
