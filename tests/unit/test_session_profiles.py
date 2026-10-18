"""세션 매물대(`volume_profiles.v1`) — 병합 규칙, dry run 의 커밋 검증기, 파티션 규칙 전수, job 끝까지(STR-32 §1-1 E2).

고정하는 계약:

* 병합: 같은 값 = 재관측(첫 수신 유지) · 다른 값 = 다음 revision(``supersedes``) · 더 굵은 봉(M5)은 M1 을 정정하지 않는다
* ``commit_partition`` 의 dry run 은 커밋이 적용할 Rust 행 규칙(``stockcore.lake_validate_rows``)으로 판정한다 —
  커밋이 거부할 행을 dry run 이 통과시키지 않는다(함정: 2026-10-11 LANE)
* ``stockcore.canonical_partition`` 은 모든 canonical dataset 에 규칙이 있다(없으면 패닉이 아니라 ValueError)
* job: lake M1 → 종목·세션 한 행, 월 파티션, 재실행 = 재관측(쓰지 않음), ``--compare`` 의 합격 조건(같은 굵기끼리 —
  lake M1 의 5분 묶음 대 크레온 5분)과 실패 원인 코드, M1 대 M5 는 측정값만
"""

from __future__ import annotations

import importlib.util
import json
import sqlite3
import sys
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import pytest

_REPO = Path(__file__).resolve().parents[2]
for extra in (_REPO / "python", _REPO / "scripts" / "ops"):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

import stockcore  # noqa: E402
from stockbot_io.jobs import _open_commit as oc  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "session_profiles_under_test", _REPO / "scripts" / "ops" / "build_session_profiles.py"
)
assert _SPEC is not None and _SPEC.loader is not None
job = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = job
_SPEC.loader.exec_module(job)

KST = ZoneInfo("Asia/Seoul")
NEW_WHEEL = hasattr(stockcore, "volume_profile_session")
needs_new_wheel = pytest.mark.skipif(
    not NEW_WHEEL,
    reason="설치된 stockcore 휠이 volume_profiles 계약·volume_profile_session 을 모른다 — 새 휠(PYTHONPATH)로 돈다",
)


def profile_row(
    ticker: str, volumes: list[int], *, source: str = "M1", available: int = 100
) -> dict:
    return {
        "profile_id": "", "market": "KR", "instrument_id": ticker, "id_scheme": "TICKER",
        "session_date": "2026-09-14", "bar_source": source, "price_scale": 0, "bin_width": 100,
        "first_bin": 710, "volumes": volumes, "total_volume": sum(volumes), "session_bars": 381,
        "first_bar_ns": 1, "last_bar_ns": 2, "source_id": "lake_m1", "source_revision": "x",
        "available_at_ns": available, "ingested_at_ns": available, "quality": "HEALTHY",
        "revision": 0, "supersedes": None,
    }  # fmt: skip


def test_merge_reobserves_revises_and_never_lets_m5_correct_m1() -> None:
    merged, added, _ = oc.merge_volume_profile_rows([], [profile_row("005930", [2, 3])])
    assert [r["profile_id"] for r in added] == ["KR:005930:2026-09-14:r0"]
    # the same values again: re-observed, nothing added
    _, again, notes = oc.merge_volume_profile_rows(
        merged, [profile_row("005930", [2, 3], available=200)]
    )
    assert again == [] and any("재관측" in n for n in notes)
    # other values later: revision 1 supersedes revision 0
    merged2, revised, _ = oc.merge_volume_profile_rows(
        merged, [profile_row("005930", [2, 4], available=300)]
    )
    assert [(r["profile_id"], r["supersedes"]) for r in revised] == [
        ("KR:005930:2026-09-14:r1", "KR:005930:2026-09-14:r0")
    ]
    # the 5-minute archive does not correct the minute profile
    _, coarse, notes = oc.merge_volume_profile_rows(
        merged2, [profile_row("005930", [9], source="M5", available=400)]
    )
    assert coarse == [] and any("M5" in n for n in notes)
    # but M1 corrects an archive profile
    m5, _, _ = oc.merge_volume_profile_rows([], [profile_row("000660", [5], source="M5")])
    _, fine, _ = oc.merge_volume_profile_rows(m5, [profile_row("000660", [5, 1], available=500)])
    assert [r["revision"] for r in fine] == [1]


class _Gc:
    no_gc = True


def test_a_dry_run_is_judged_by_the_commits_rules(tmp_path: Path) -> None:
    """The trap: `commit_partition` returned before any Rust rule on a dry run."""
    bad = {
        "value_id": "", "market": "XX", "instrument_id": "005930", "id_scheme": "TICKER",
        "permanent_id": None, "session_date": "2026-09-14", "metric_id": "TRADED_VALUE",
        "source_metric_id": "ACC_TRDVAL", "value_raw": 1, "value_scale": 0, "currency": "KRW",
        "basis": "KRX_ONLY", "volume": 1, "source_id": "krx_daily", "source_revision": "x",
        "occurred_at_ns": 1, "available_at_ns": 2, "ingested_at_ns": 3, "quality": "HEALTHY",
        "revision": 0, "supersedes": None,
    }  # fmt: skip
    with pytest.raises(ValueError):
        oc.commit_partition(
            tmp_path / "lake", "daily_values", "market=KR/period=2026", [bad], writer_id="t",
            dry_run=True, gc_args=_Gc(), now_ns=lambda: 1, label="t",
        )  # fmt: skip
    assert not (tmp_path / "lake").exists()  # nothing written


CANONICAL = ["fundamentals", "events", "corporate_actions", "relations", "daily_values",
             "investor_flows", "break_verdicts", "volume_profiles"]  # fmt: skip


@needs_new_wheel
def test_every_canonical_dataset_has_a_partition_rule() -> None:
    for dataset in CANONICAL:
        kwargs = {"market": "KR"}
        if dataset == "events":
            kwargs.update(source_id="dart_ds005", event_kind="MAJOR_REPORT")
        if dataset == "relations":
            with pytest.raises(ValueError, match="relations_partition"):
                stockcore.canonical_partition(dataset, "2026-09-14", **kwargs)
            continue
        assert stockcore.canonical_partition(dataset, "2026-09-14", **kwargs).startswith(
            "market=KR/"
        )
    assert (
        stockcore.canonical_partition("volume_profiles", "2026-09-14", market="KR")
        == "market=KR/period=2026-09"
    )


def _ns(day: str, hhmm: str) -> int:
    return int(datetime.fromisoformat(f"{day}T{hhmm}:00").replace(tzinfo=KST).timestamp() * 1e9)


def _minutes(day: str) -> list[dict]:
    rows = []
    for k, (hhmm, price, volume) in enumerate(
        [("09:00", 71000, 30), ("09:01", 71200, 20), ("15:30", 71500, 50)]
    ):
        rows.append({
            "instrument_id": "005930", "market": "KR", "ts_ns": _ns(day, hhmm), "open": price, "high": price,
            "low": price, "close": price, "price_scale": 0, "volume": volume, "turnover": price * volume,
            "pit_available_at_ns": _ns(day, "20:00"), "quality": "HEALTHY",
            "source_id": "kis_domestic_minute_history", "revision": 0,
        })  # fmt: skip
        del k
    return rows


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
def test_the_job_writes_one_row_per_ticker_session_and_a_rerun_writes_nothing(
    tmp_path: Path, monkeypatch
) -> None:
    monkeypatch.setattr(job, "daily_check_of", _DailyStub("COVERED"))
    lake = tmp_path / "lake"
    stockcore.lake_commit_bars(str(lake), "KR", "M1", "2026-09-14", _minutes("2026-09-14"), writer_id="t",
                               source_revisions=["id-scheme:raw", "t"], expected_prev=0)  # fmt: skip
    argv = ["--market", "KR", "--lake-root", str(lake), "--state-dir", str(tmp_path / "s"),
            "--from", "2026-09-01", "--to", "2026-09-30", "--no-gc"]  # fmt: skip
    assert job.main(argv) == job.EXIT_OK
    got = stockcore.lake_read_rows(str(lake), "volume_profiles", "market=KR/period=2026-09")
    assert len(got["rows"]) == 1
    row = got["rows"][0]
    # tick 100 at the high 71,500: bins 710 (71,000), 712 (71,200), 715 (71,500)
    assert (row["bin_width"], row["first_bin"], row["volumes"]) == (100, 710, [30, 0, 20, 0, 0, 50])
    assert row["profile_id"] == "KR:005930:2026-09-14:r0" and row["bar_source"] == "M1"
    assert row["quality"] == "HEALTHY"  # every minute HEALTHY, the daily bar covered
    assert row["source_revision"].endswith(" + D1 stub 2026-09-14")
    assert job.main(argv) == job.EXIT_OK
    assert (
        len(
            stockcore.lake_read_rows(str(lake), "volume_profiles", "market=KR/period=2026-09")[
                "rows"
            ]
        )
        == 1
    )


@needs_new_wheel
@pytest.mark.parametrize("auction", [50, 80])
def test_compare_measures_the_overlap_against_the_archive(tmp_path: Path, auction: int) -> None:
    lake = tmp_path / "lake"
    stockcore.lake_commit_bars(str(lake), "KR", "M1", "2026-09-01", _minutes("2026-09-01"), writer_id="t",
                               source_revisions=["id-scheme:raw", "t"], expected_prev=0)  # fmt: skip
    db = tmp_path / "kr.sqlite3"
    con = sqlite3.connect(db)
    con.execute("create table coverage (symbol text, timeframe text, fetched_at text)")
    con.execute(
        "create table bars (symbol text, timeframe text, ts integer, open integer, high integer, low integer, close integer, volume integer)"
    )
    con.execute("insert into coverage values ('A005930', '5m', '2026-09-01T00:00:00Z')")
    # 5-minute bars labelled at their end: 09:05 holds 09:00..09:01, 15:30 the auction
    for end, price, volume in [("09:05", 71200, 50), ("15:30", 71500, auction)]:
        lo, hi = (71000, 71200) if end == "09:05" else (price, price)
        con.execute("insert into bars values ('A005930', '5m', ?, ?, ?, ?, ?, ?)",
                    (_ns("2026-09-01", end) // 10**9, lo, hi, lo, price, volume))  # fmt: skip
    con.commit()
    con.close()
    argv = ["--market", "KR", "--lake-root", str(lake), "--state-dir", str(tmp_path / "s"),
            "--from", "2026-09-01", "--to", "2026-09-01", "--compare", "--creon-db", str(db)]  # fmt: skip
    code = job.main(argv)
    report = json.loads(
        next((tmp_path / "s" / "logs" / "session_profiles").glob("*.json")).read_text(
            encoding="utf-8"
        )
    )
    result = report["compare_result"]
    # Grain alone: lake bins 710..715 = [30, 0, 20, 0, 0, 50] → POC 715, VA 712..715 (70 of 100);
    # its 5-minute roll-up spreads the 09:00 bucket's 50 over 710..712 = [16, 17, 17] → VA 711..715.
    # VA overlap 4/5 = 0.8 < 0.9: measured, not a pass condition.
    assert result["granularity_effect"] == {
        "basis": "lake M1 vs the same bars rolled to 5m (not a pass condition)",
        "pairs": 1, "passed": 0, "share": 0.0,
    }  # fmt: skip
    if auction == 50:
        # Same bars at the same grain: the archive matches the lake.
        assert (result["pairs"], result["passed"], result["causes"]) == (1, 1, {})
        assert code == job.EXIT_OK
        return
    # The archive's last bar holds 80, the lake's auction 50; the rest agrees: the archive's off-hours fold.
    assert (result["pairs"], result["passed"]) == (1, 0)
    assert result["causes"] == {"CREON_OFFHOURS_CLOSE_FOLDED": 1}
    fail = result["first_fails"][0]
    assert (fail["cause"], fail["total_diff"]) == (
        "CREON_OFFHOURS_CLOSE_FOLDED",
        round(30 / 130, 5),
    )
    assert code == job.EXIT_COMPARE


@needs_new_wheel
def test_last_sessions_reads_the_latest_committed_minutes_and_refuses_a_mixed_range(
    tmp_path: Path,
) -> None:
    lake = tmp_path / "lake"
    for day in ("2026-09-14", "2026-09-15"):
        stockcore.lake_commit_bars(str(lake), "KR", "M1", day, _minutes(day), writer_id="t",
                                   source_revisions=["id-scheme:raw", "t"], expected_prev=0)  # fmt: skip
    base = [
        "--market",
        "KR",
        "--lake-root",
        str(lake),
        "--state-dir",
        str(tmp_path / "s"),
        "--dry-run",
    ]
    assert job.main([*base, "--last-sessions", "1"]) == job.EXIT_OK
    report = json.loads(
        next((tmp_path / "s" / "logs" / "session_profiles").glob("*.json")).read_text(
            encoding="utf-8"
        )
    )
    assert (report["from"], report["to"], report["sessions"]) == ("2026-09-15", "2026-09-15", 1)
    assert job.main([*base, "--last-sessions", "1", "--from", "2026-09-14"]) == job.EXIT_USAGE
    assert job.main(base) == job.EXIT_USAGE


def test_a_profile_takes_the_worst_bar_quality_and_a_creon_profile_is_degraded() -> None:
    """원천이 DEGRADED 인데 매물대 행이 HEALTHY 면 정상 둔갑(AGENTS §3, 리드 10-18) — 봉 품질 중 가장 나쁜 것, 크레온 = 접힌 봉."""
    assert job.row_quality(["HEALTHY"]) == "HEALTHY"
    assert job.row_quality(["HEALTHY", "DEGRADED"]) == "DEGRADED"
    assert job.row_quality(None, folded=True) == "DEGRADED"
    prof = {"price_scale": 0, "bin_width": 100, "first_bin": 710, "volumes": [1], "total_volume": 1,
            "session_bars": 1, "first_bar_ns": 1, "last_bar_ns": 1}  # fmt: skip
    row = job.row_of("US", "NVDA", "2026-09-14", "M1", "lake_m1", "bars@gen-1", prof, 9, job.row_quality(["DEGRADED"]))
    assert row["quality"] == "DEGRADED"
