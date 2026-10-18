"""세션 거래량 차(`session_deltas.v1`) — 병합 규칙, 정규장 초 창, trade_flow 읽기, 파티션 묶기, 행 조립, job 끝까지(정민님
결정 2026-10-18, 데스크 CVD 창).

고정하는 계약:

* 병합: 키 = 시장·티커·세션·방법 · 같은 값 = 재관측(첫 수신 유지, 계보만 다르면 재관측) · 다른 값 = 다음 revision
  (``supersedes``) · 더 굵은 봉(M5)은 M1 을 정정하지 않는다 · 근사와 실측은 서로 정정하지 않는다
* 정규장 초 = KR 현지 [09:00:00, 15:31:00) · US [09:30:00, 16:00:00), (종목, 초)마다 가장 높은 revision, 시각순
* 행: 근사 = ``bars_volume`` 이 매수+매도+미분류 그대로(0 이면 행 없음), 실측 = M1 거래량과 side_source 하나
* ``--last-sessions N`` = lake M1 의 최근 N 세션(lake_m1·trade_flow 공통), creon 은 KR·``--from/--to`` 만
* job(새 휠): lake M1 → 종목·세션 한 근사 행, 연도 × 버킷 파티션, 재실행 = 재관측 · trade_flow → 실측 행
"""

from __future__ import annotations

import importlib.util
import json
import sys
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import pyarrow as pa
import pyarrow.parquet as pq
import pytest

_REPO = Path(__file__).resolve().parents[2]
for extra in (_REPO / "python", _REPO / "scripts" / "ops"):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

import stockcore  # noqa: E402
from stockbot_io.jobs import _open_commit as oc  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "session_deltas_under_test", _REPO / "scripts" / "ops" / "build_session_deltas.py"
)
assert _SPEC is not None and _SPEC.loader is not None
job = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = job
_SPEC.loader.exec_module(job)

KST = ZoneInfo("Asia/Seoul")
NEW_WHEEL = hasattr(stockcore, "volume_delta_bars")
needs_new_wheel = pytest.mark.skipif(
    not NEW_WHEEL,
    reason="설치된 stockcore 휠이 session_deltas 계약·volume_delta_bars 를 모른다 — 새 휠(PYTHONPATH)로 돈다",
)
DAY = "2026-09-14"


def _ns(day: str, hms: str, tz: ZoneInfo = KST) -> int:
    return (
        int(datetime.fromisoformat(f"{day}T{hms}").replace(tzinfo=tz).timestamp()) * 1_000_000_000
    )


# ── 병합 ────────────────────────────────────────────────────────────────────


def delta_row(ticker: str, buy: int, sell: int, *, method: str = "APPROX_BARS", resolution: str = "M1",
              available: int = 100, source_revision: str = "x") -> dict:  # fmt: skip
    measured = method == "MEASURED_FLOW"
    net = buy - sell
    return {
        "delta_id": "", "market": "KR", "instrument_id": ticker, "id_scheme": "TICKER", "session_date": DAY,
        "method": method, "resolution": "S1" if measured else resolution,
        "side_source": "CCLD_DVSN" if measured else "BAR_POLARITY", "buy_volume": buy, "sell_volume": sell,
        "other_volume": 0, "path_high": max(net, 0), "path_low": min(net, 0), "units": 3,
        "bars_volume": buy + sell, "first_unit_ns": 1, "last_unit_ns": 2, "rule": "r", "source_id": "lake_m1",
        "source_revision": source_revision, "available_at_ns": available, "ingested_at_ns": available,
        "quality": "HEALTHY", "revision": 0, "supersedes": None,
    }  # fmt: skip


def test_merge_reobserves_revises_and_keeps_methods_and_grains_apart() -> None:
    merged, added, _ = oc.merge_session_delta_rows(
        [], [delta_row("005930", 5, 3), delta_row("005930", 4, 4, method="MEASURED_FLOW")]
    )
    assert [r["delta_id"] for r in added] == [
        "KR:005930:2026-09-14:APPROX_BARS:r0",
        "KR:005930:2026-09-14:MEASURED_FLOW:r0",
    ]
    # the same values from another input generation: re-observed, nothing added
    _, again, notes = oc.merge_session_delta_rows(
        merged, [delta_row("005930", 5, 3, available=200, source_revision="y")]
    )
    assert again == [] and any("재관측 세션 거래량 차" in n for n in notes)
    # other values later: revision 1 supersedes revision 0 of the same method only
    merged2, revised, _ = oc.merge_session_delta_rows(
        merged, [delta_row("005930", 6, 3, available=300)]
    )
    assert [(r["delta_id"], r["supersedes"]) for r in revised] == [
        ("KR:005930:2026-09-14:APPROX_BARS:r1", "KR:005930:2026-09-14:APPROX_BARS:r0")
    ]
    # the 5-minute archive does not correct the minute delta
    _, coarse, notes = oc.merge_session_delta_rows(
        merged2, [delta_row("005930", 9, 1, resolution="M5", available=400)]
    )
    assert coarse == [] and any("M5" in n and "거래량 차" in n for n in notes)
    # an earlier observation arriving late is held
    _, late, notes = oc.merge_session_delta_rows(
        merged2, [delta_row("005930", 7, 7, available=150)]
    )
    assert late == [] and any("뒤늦게" in n for n in notes)
    # but M1 corrects an archive delta
    m5, _, _ = oc.merge_session_delta_rows([], [delta_row("000660", 5, 1, resolution="M5")])
    _, fine, _ = oc.merge_session_delta_rows(m5, [delta_row("000660", 5, 2, available=500)])
    assert [r["revision"] for r in fine] == [1]
    assert "session_deltas" in oc.MERGES and "session_deltas" in oc.RUST_MERGED


# ── 정규장 초 · trade_flow ────────────────────────────────────────────────────


def test_the_regular_session_windows() -> None:
    assert job.regular_window_ns("KR", DAY) == (_ns(DAY, "09:00:00"), _ns(DAY, "15:31:00"))
    ny = ZoneInfo("America/New_York")
    assert job.regular_window_ns("US", DAY) == (_ns(DAY, "09:30:00", ny), _ns(DAY, "16:00:00", ny))


def flow_table(rows: list[tuple[str, str, int, int, int, int, str]]) -> pa.Table:
    """(ticker, HH:MM:SS, revision, buy, sell, other, side_source) → trade_flow.v1 columns the job reads."""
    return pa.table({
        "instrument_id": pa.array([r[0] for r in rows], pa.string()),
        "ts_ns": pa.array([_ns(DAY, r[1]) for r in rows], pa.int64()),
        "revision": pa.array([r[2] for r in rows], pa.uint32()),
        "buy_volume": pa.array([r[3] for r in rows], pa.int64()),
        "sell_volume": pa.array([r[4] for r in rows], pa.int64()),
        "other_volume": pa.array([r[5] for r in rows], pa.int64()),
        "side_source": pa.array([r[6] for r in rows], pa.string()),
    })  # fmt: skip


FLOW = [
    ("005930", "08:59:59", 0, 9, 0, 0, "CCLD_DVSN"),  # the pre-open: outside
    ("005930", "09:00:01", 0, 0, 3, 0, "CCLD_DVSN"),
    ("005930", "09:00:00", 0, 5, 0, 0, "CCLD_DVSN"),
    ("005930", "09:00:00", 1, 7, 0, 1, "CCLD_DVSN"),  # restated second: the higher revision
    ("005930", "15:30:59", 0, 0, 0, 4, "CCLD_DVSN"),  # the closing auction's second
    ("005930", "15:31:00", 0, 8, 0, 0, "CCLD_DVSN"),  # after the close: outside
    ("000660", "10:00:00", 0, 2, 0, 0, "CCLD_DVSN"),
    ("000660", "10:00:01", 0, 0, 2, 0, "BIVL_ASVL_DELTA"),
]


def test_flow_seconds_keep_the_regular_session_and_the_highest_revision() -> None:
    got = job.flow_seconds(flow_table(FLOW), job.regular_window_ns("KR", DAY))
    samsung = got["005930"]
    assert samsung["ts_ns"] == [_ns(DAY, "09:00:00"), _ns(DAY, "09:00:01"), _ns(DAY, "15:30:59")]
    assert (samsung["buy"], samsung["sell"], samsung["other"]) == ([7, 0, 0], [0, 3, 0], [1, 0, 4])
    assert samsung["side_sources"] == ["CCLD_DVSN"]
    # two side sources in one session: the job skips it
    assert got["000660"]["side_sources"] == ["BIVL_ASVL_DELTA", "CCLD_DVSN"]
    assert job.flow_seconds(flow_table(FLOW[:1]), job.regular_window_ns("KR", DAY)) == {}


def raw_files(lake_root: Path, dataset: str, partition: str) -> tuple[int, list[str]] | None:
    """Hand-written partitions (no manifest): the CURRENT generation's files — the stand-in for the lake's verified
    files (`stockcore.lake_verified_files`, verified in stock-lake `golden_visit`)."""
    part = lake_root / dataset / partition
    current = part / "CURRENT"
    if not current.exists():
        return None
    gen = int(current.read_text().strip())
    return gen, sorted(str(f) for f in (part / f"gen-{gen}").glob("*.parquet"))


def test_trade_flow_day_reads_each_buckets_current_generation(tmp_path: Path) -> None:
    lake = tmp_path / "lake"
    folder = lake / "trade_flow" / "market=KR" / "tf=S1" / f"date={DAY}"
    for bucket, gen, rows in [(3, 2, FLOW[:6]), (11, 1, FLOW[6:])]:
        part = folder / f"bucket={bucket:02}"
        (part / f"gen-{gen}").mkdir(parents=True)
        pq.write_table(flow_table(rows), part / f"gen-{gen}" / "part-00000.parquet")
        (part / "CURRENT").write_text(str(gen))
    # an older generation of bucket 3 that CURRENT no longer names is not read
    (folder / "bucket=03" / "gen-1").mkdir()
    pq.write_table(flow_table([("005930", "11:00:00", 0, 99, 0, 0, "CCLD_DVSN")]),
                   folder / "bucket=03" / "gen-1" / "part-00000.parquet")  # fmt: skip
    seconds, lineage = job.trade_flow_day(lake, "KR", DAY, None, raw_files)
    assert sorted(seconds) == ["000660", "005930"]
    assert seconds["005930"]["buy"] == [7, 0, 0]
    assert lineage["005930"] == f"trade_flow/market=KR/tf=S1/date={DAY}/bucket=03@gen-2"
    assert lineage["000660"] == f"trade_flow/market=KR/tf=S1/date={DAY}/bucket=11@gen-1"
    only, _ = job.trade_flow_day(lake, "KR", DAY, {"000660"}, raw_files)
    assert sorted(only) == ["000660"]
    assert job.trade_flow_day(lake, "KR", "2026-09-15", None, raw_files) == ({}, {})


# ── 파티션 묶기 · 행 조립 · 세션 고르기 ───────────────────────────────────────


def test_rows_group_by_their_partition() -> None:
    rows = [{"instrument_id": t, "session_date": d} for t, d in
            [("A", "2026-09-14"), ("B", "2026-09-14"), ("A", "2025-12-30"), ("A", "2026-09-15")]]  # fmt: skip
    groups = job.group_by_partition(rows, lambda r: f"{r['session_date'][:4]}/{r['instrument_id']}")
    assert {k: [r["session_date"] for r in v] for k, v in groups.items()} == {
        "2026/A": ["2026-09-14", "2026-09-15"],
        "2026/B": ["2026-09-14"],
        "2025/A": ["2025-12-30"],
    }


DELTA = {"buy": 70, "sell": 0, "other": 30, "path_high": 70, "path_low": 0, "units": 3}


def test_an_approximate_row_signs_exactly_its_bars_and_a_dead_session_has_none() -> None:
    cols = {"ts_ns": [_ns(DAY, "09:00:00"), _ns(DAY, "09:01:00"), _ns(DAY, "15:30:00")]}
    row = job.approx_row(
        "KR", "005930", DAY, "M1", "lake_m1", "bars@gen-7", cols, DELTA, "rule-1", 123
    )
    assert row is not None
    assert (row["method"], row["resolution"], row["side_source"]) == (
        "APPROX_BARS",
        "M1",
        "BAR_POLARITY",
    )
    assert (row["buy_volume"], row["sell_volume"], row["other_volume"], row["bars_volume"]) == (
        70,
        0,
        30,
        100,
    )
    assert (row["first_unit_ns"], row["last_unit_ns"]) == (cols["ts_ns"][0], cols["ts_ns"][-1])
    assert (row["available_at_ns"], row["ingested_at_ns"], row["rule"]) == (123, 123, "rule-1")
    assert (row["delta_id"], row["revision"], row["supersedes"]) == ("", 0, None)
    # every column of the contract, nothing else
    assert list(row) == [
        "delta_id", "market", "instrument_id", "id_scheme", "session_date", "method", "resolution",
        "side_source", "buy_volume", "sell_volume", "other_volume", "path_high", "path_low", "units",
        "bars_volume", "first_unit_ns", "last_unit_ns", "rule", "source_id", "source_revision",
        "available_at_ns", "ingested_at_ns", "quality", "revision", "supersedes",
    ]  # fmt: skip
    dead = dict(DELTA, buy=0, other=0, path_high=0)
    assert job.approx_row("KR", "005930", DAY, "M1", "lake_m1", "x", cols, dead, "r", 1) is None


def test_a_measured_row_carries_the_feeds_side_and_the_minutes_volume() -> None:
    seconds = {"ts_ns": [5, 9], "side_sources": ["BIVL_ASVL_DELTA"]}
    row = job.measured_row("US", "AAPL", DAY, seconds, DELTA, 400, "rule-1", "flow + bars", 77)
    assert (row["method"], row["resolution"], row["side_source"]) == (
        "MEASURED_FLOW",
        "S1",
        "BIVL_ASVL_DELTA",
    )
    assert (row["bars_volume"], row["source_id"], row["source_revision"]) == (
        400,
        "trade_flow",
        "flow + bars",
    )
    assert (row["first_unit_ns"], row["last_unit_ns"]) == (5, 9)
    # G2-T4 3: seconds that do not cover the minutes' volume within 98-102 % are DEGRADED, whatever the bars' quality.
    total = int(DELTA["buy"]) + int(DELTA["sell"]) + int(DELTA["other"])
    covered = job.measured_row("US", "AAPL", DAY, seconds, DELTA, total, "r", "x", 77, bar_qualities=["HEALTHY"])
    assert covered["quality"] == "HEALTHY"
    short = job.measured_row("US", "AAPL", DAY, seconds, DELTA, total * 2, "r", "x", 77, bar_qualities=["HEALTHY"])
    assert short["quality"] == "DEGRADED"
    assert job.measured_coverage_ppm(DELTA, total * 2) == 500_000
    assert job.measured_coverage_ppm(DELTA, 0) is None
    # Lead 2026-10-19 ①: minutes short of the daily bar make the row DEGRADED even when the seconds cover them.
    unjudged = job.measured_row("US", "AAPL", DAY, seconds, DELTA, total, "r", "x", 77, bar_qualities=["HEALTHY"],
                                daily_ok=False)  # fmt: skip
    assert unjudged["quality"] == "DEGRADED"


def test_an_approximate_row_short_of_its_daily_bar_is_degraded() -> None:
    cols = {"ts_ns": [_ns(DAY, "09:00:00")], "qualities": ["HEALTHY"]}
    ok = job.approx_row("KR", "005930", DAY, "M1", "lake_m1", "x", cols, DELTA, "r", 1)
    short = job.approx_row("KR", "005930", DAY, "M1", "lake_m1", "x", cols, DELTA, "r", 1, daily_ok=False)
    assert ok is not None and short is not None
    assert (ok["quality"], short["quality"]) == ("HEALTHY", "DEGRADED")


def _m1_days(lake: Path, days: list[str]) -> None:
    for day in days:
        part = lake / "bars" / "market=KR" / "tf=M1" / f"date={day}"
        part.mkdir(parents=True)
        (part / "CURRENT").write_text("1")


def test_the_sessions_are_the_lake_minutes(tmp_path: Path) -> None:
    lake = tmp_path / "lake"
    _m1_days(lake, ["2026-09-11", "2026-09-14", "2026-09-15"])
    # G2-T4 3: a day committed in buckets is a session too (never dropped silently).
    bucketed = lake / "bars" / "market=KR" / "tf=M1" / "date=2026-09-17" / "bucket=03"
    bucketed.mkdir(parents=True)
    (bucketed / "CURRENT").write_text("1")
    assert job.session_days(lake, "KR", "2026-09-17", "2026-09-17", None) == ["2026-09-17"]
    (lake / "bars" / "market=KR" / "tf=M1" / "date=2026-09-16").mkdir()  # no CURRENT: not committed
    assert job.session_days(lake, "KR", None, None, 2) == ["2026-09-15", "2026-09-17"]
    assert job.session_days(lake, "KR", "2026-09-12", "2026-09-30", None) == [
        "2026-09-14",
        "2026-09-15",
        "2026-09-17",
    ]
    assert job.session_days(lake, "KR", "2026-09-12", None, 2) is None
    assert job.session_days(lake, "KR", None, None, 0) is None
    assert job.session_days(lake, "KR", None, None, None) is None


def test_usage_is_refused_before_any_read(tmp_path: Path) -> None:
    lake = tmp_path / "lake"
    _m1_days(lake, ["2026-09-14"])
    base = ["--lake-root", str(lake), "--state-dir", str(tmp_path / "s")]
    assert job.main(["--market", "US", *base, "--source", "creon_kr_5m", "--creon-db", "x",
                     "--from", DAY, "--to", DAY]) == job.EXIT_USAGE  # fmt: skip
    assert job.main(["--market", "KR", *base, "--source", "creon_kr_5m", "--creon-db", "x",
                     "--last-sessions", "3"]) == job.EXIT_USAGE  # fmt: skip
    assert job.main(["--market", "KR", *base, "--source", "trade_flow", "--last-sessions", "1",
                     "--from", DAY]) == job.EXIT_USAGE  # fmt: skip
    assert (
        job.main(["--market", "KR", *base, "--from", "2026-10-01", "--to", "2026-10-02"])
        == job.EXIT_USAGE
    )
    assert job.main(["--market", "US", *base, "--last-sessions", "1"]) == job.EXIT_USAGE


# ── 새 휠: 커널 바인딩 · job 끝까지 ───────────────────────────────────────────


@needs_new_wheel
def test_the_kernel_bindings() -> None:
    # The kernel's own example: up 10, down 30, a doji above the previous close 5, up 20.
    assert stockcore.volume_delta_bars([100, 102, 100, 100], [102, 100, 100, 104], [10, 30, 5, 20]) == {
        "buy": 35, "sell": 30, "other": 0, "path_high": 10, "path_low": -20, "units": 4,
    }  # fmt: skip
    assert stockcore.volume_delta_seconds([10, 0, 0], [0, 25, 5], [0, 1, 0]) == {
        "buy": 10, "sell": 30, "other": 1, "path_high": 10, "path_low": -20, "units": 3,
    }  # fmt: skip
    assert stockcore.VOLUME_DELTA_RULE.startswith("volume-delta.")
    with pytest.raises(ValueError):
        stockcore.volume_delta_seconds([1], [-1], [0])
    with pytest.raises(ValueError):
        stockcore.canonical_partition("volume_profiles", DAY, market="KR", instrument_id="005930")
    with pytest.raises(ValueError):
        stockcore.canonical_partition("session_deltas", DAY, market="KR")


def _minutes(day: str) -> list[dict]:
    rows = []
    for hhmm, price, volume in [("09:00", 71000, 30), ("09:01", 71200, 20), ("15:30", 71500, 50)]:
        rows.append({
            "instrument_id": "005930", "market": "KR", "ts_ns": _ns(day, f"{hhmm}:00"), "open": price,
            "high": price, "low": price, "close": price, "price_scale": 0, "volume": volume,
            "turnover": price * volume, "pit_available_at_ns": _ns(day, "20:00:00"), "quality": "HEALTHY",
            "source_id": "kis_domestic_minute_history", "revision": 0,
        })  # fmt: skip
    return rows


def _read(lake: Path) -> list[dict]:
    part = stockcore.canonical_partition("session_deltas", DAY, market="KR", instrument_id="005930")
    return stockcore.lake_read_rows(str(lake), "session_deltas", part)["rows"]


class _DailyStub:
    """`session_daily_check.daily_check_of` stand-in: every session judged ``code`` (the rule's own tests are
    `test_session_daily_check.py`; these job tests need no daily bars in their lake)."""

    def __init__(self, code: str) -> None:
        self.code = code

    def __call__(self, *_args):
        return self

    def lineage(self, day: str) -> str:
        return f"D1 stub {day}"

    def verdict(self, day: str, ticker: str, m1_sum: int):
        import session_daily_check as dc

        return dc.Verdict(self.code, 1_000_000, m1_sum)

    def report(self) -> dict:
        return {"stub": self.code}


@needs_new_wheel
def test_the_job_writes_both_methods_and_a_rerun_writes_nothing(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setattr(job, "daily_check_of", _DailyStub("COVERED"))
    lake = tmp_path / "lake"
    stockcore.lake_commit_bars(str(lake), "KR", "M1", DAY, _minutes(DAY), writer_id="t",
                               source_revisions=["id-scheme:raw", "t"], expected_prev=0)  # fmt: skip
    base = [
        "--market",
        "KR",
        "--lake-root",
        str(lake),
        "--state-dir",
        str(tmp_path / "s"),
        "--no-gc",
    ]
    assert job.main([*base, "--last-sessions", "1"]) == job.EXIT_OK
    (row,) = _read(lake)
    # 09:00 a doji with no previous bar: unclassified; 09:01 a doji above it: buy; 15:30 a doji above: buy.
    assert (row["buy_volume"], row["sell_volume"], row["other_volume"], row["bars_volume"]) == (
        70,
        0,
        30,
        100,
    )
    assert (row["path_high"], row["path_low"], row["units"]) == (70, 0, 3)
    assert row["delta_id"] == "KR:005930:2026-09-14:APPROX_BARS:r0"
    assert row["rule"] == stockcore.VOLUME_DELTA_RULE
    assert job.main([*base, "--last-sessions", "1"]) == job.EXIT_OK
    assert len(_read(lake)) == 1

    # The socket's seconds of the same session: one measured row beside it, compared with the minutes.
    part = lake / "trade_flow" / "market=KR" / "tf=S1" / f"date={DAY}" / "bucket=00"
    (part / "gen-1").mkdir(parents=True)
    pq.write_table(flow_table(FLOW[:6]), part / "gen-1" / "part-00000.parquet")
    (part / "CURRENT").write_text("1")
    # The hand-written trade_flow partition has no manifest: its files stand in for the verified ones (the M1 day is
    # committed by the lake's own writer and verified as such).
    real = job.verified_files

    def files_of(lake_root: Path, dataset: str, partition: str):
        return raw_files(lake_root, dataset, partition) if dataset == "trade_flow" else real(lake_root, dataset, partition)

    import build_session_profiles as profiles

    monkeypatch.setattr(job, "verified_files", files_of)
    monkeypatch.setattr(profiles, "verified_files", files_of)
    assert job.main([*base, "--source", "trade_flow", "--last-sessions", "1"]) == job.EXIT_OK
    rows = sorted(_read(lake), key=lambda r: r["method"])
    assert [r["method"] for r in rows] == ["APPROX_BARS", "MEASURED_FLOW"]
    measured = rows[1]
    assert (measured["buy_volume"], measured["sell_volume"], measured["other_volume"]) == (7, 3, 5)
    # Running net: 7 (09:00:00, revision 1), 4 (09:00:01), 4 (15:30:59); 08:59:59 and 15:31:00 are outside.
    assert (measured["path_high"], measured["path_low"], measured["units"]) == (7, 0, 3)
    # 15 of the minutes' 100 shares measured: DEGRADED (G2-T4 3).
    assert measured["quality"] == "DEGRADED"
    assert (measured["side_source"], measured["bars_volume"]) == ("CCLD_DVSN", 100)
    report = json.loads(sorted((tmp_path / "s" / "logs" / "session_deltas").glob("KR-trade_flow-*.json"))[-1]
                        .read_text(encoding="utf-8"))  # fmt: skip
    assert report["exit"] == job.EXIT_OK and report["rows"] == 1


def test_a_row_takes_the_worst_input_quality() -> None:
    """원천이 DEGRADED 인데 파생 행이 HEALTHY 면 정상 둔갑(AGENTS §3) — 입력 봉 품질 중 가장 나쁜 것, 크레온은 접힌 봉 때문에 DEGRADED."""
    assert job.row_quality(["HEALTHY"]) == "HEALTHY"
    assert job.row_quality(["DEGRADED", "HEALTHY"]) == "DEGRADED"
    assert job.row_quality(None) == "DEGRADED"
    assert job.row_quality(["HEALTHY"], folded=True) == "DEGRADED"
    cols = {"ts_ns": [_ns(DAY, "09:00:00"), _ns(DAY, "09:01:00")], "qualities": ["DEGRADED", "HEALTHY"]}
    lake = job.approx_row("US", "NVDA", DAY, "M1", "lake_m1", "bars@gen-7", cols, DELTA, "rule-1", 123)
    assert lake is not None and lake["quality"] == "DEGRADED"
    clean = job.approx_row(
        "KR", "005930", DAY, "M1", "lake_m1", "bars@gen-7", {**cols, "qualities": ["HEALTHY"]}, DELTA, "rule-1", 123
    )
    assert clean is not None and clean["quality"] == "HEALTHY"
    creon = job.approx_row(
        "KR", "005930", DAY, "M5", "creon_kr_5m", "creon:x", {"ts_ns": cols["ts_ns"]}, DELTA, "rule-1", 123
    )
    assert creon is not None and creon["quality"] == "DEGRADED"
