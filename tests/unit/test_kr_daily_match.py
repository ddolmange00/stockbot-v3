"""국장 일봉 일치 검증 작업(`scripts/ops/data_jobs/kr_daily_match.py`, DESK-1101-RUN P1-6(a)) — 무네트워크 · tmp_path.

* KRX 단독(``J``) · 원주가(``1``) 로 묻고, 답의 날마다 한 행 + 세션 당일 행이 없는 종목은 ``NO_ROW``.
* 휴장(어느 종목에도 세션 당일 행 없음)은 그날 행을 쓰지 않는다 — 일치 연속을 끊지 않게.
* 18:10 KST 전 당일 실행은 KIS 를 부르지 않는다(시간외 단일가 전 값).
* 한 종목 실패는 그 종목 행(``FAILED``)·종료 3, 대조는 ``stock-analysis kr-daily-match --mode commit``.
"""
from __future__ import annotations

import importlib.util
import sys
from datetime import UTC, date, datetime
from pathlib import Path

import pyarrow.parquet as pq

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"


def _load(name: str):
    if str(_JOBS) not in sys.path:
        sys.path.insert(0, str(_JOBS))
    spec = importlib.util.spec_from_file_location(f"refdata_job_{name}", _JOBS / f"{name}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


job = _load("kr_daily_match")

#: 2026-11-04 19:00 KST.
EVENING = datetime(2026, 11, 4, 10, 0, tzinfo=UTC)


def _row(ymd: str, close: int, volume: int) -> dict[str, str]:
    return {"stck_bsop_date": ymd, "stck_oprc": str(close - 10), "stck_hgpr": str(close + 20),
            "stck_lwpr": str(close - 30), "stck_clpr": str(close), "acml_vol": str(volume),
            "acml_tr_pbmn": str(close * volume)}  # fmt: skip


class _Kis:
    def __init__(self, answers: dict[str, list[dict[str, str]] | Exception]) -> None:
        self.answers = answers
        self.asked: list[tuple[str, str, dict[str, str]]] = []

    def get(self, path: str, tr_id: str, params):
        self.asked.append((path, tr_id, dict(params)))
        answer = self.answers[params["FID_INPUT_ISCD"]]
        if isinstance(answer, Exception):
            raise answer
        return {"rt_cd": "0", "output2": answer}


def _refs(found: dict[str, dict[str, tuple[int, int, int, int]]]):
    def refs(root, market, tf, day, sources, start_ns, end_ns):
        assert (market, tf, sources) == ("KR", "D1", ["krx_openapi"])
        return found.get(day, {})
    return refs


class _Proc:
    def __init__(self, code: int = 0) -> None:
        self.calls: list[list[str]] = []
        self.code = code

    def __call__(self, argv, **kw):
        self.calls.append(list(argv))

        class Done:
            returncode = self.code
            stdout = "kr-daily-match snapshots=1 sessions=1 consecutive_match=0/5 pass=false\n"
            stderr = ""
        return Done()


def _log(data_root: Path) -> str:
    return "\n".join(p.read_text(encoding="utf-8") for p in (data_root / "state" / "logs" / "kr_daily_match").glob("*.log"))


def test_the_evening_bars_are_kept_per_day_and_checked(tmp_path: Path) -> None:
    kis = _Kis({
        "005930": [_row("20261104", 70_000, 1_000), _row("20261103", 69_000, 900)],
        "000660": [_row("20261103", 200_000, 50)],  # 4 Nov missing: NO_ROW
        "035420": RuntimeError("EGW00201 rate"),
    })  # fmt: skip
    proc = _Proc()
    refs = _refs({"2026-11-03": {"005930": (69_000, 69_020, 68_970, 0), "000660": (1, 1, 1, 0), "035420": (1, 1, 1, 0)}})
    code = job.main(["--data-root", str(tmp_path), "--env-file", ""], client=kis, refs=refs, runner=proc, now=EVENING)
    assert code == job.rd.EXIT_PARTIAL  # one symbol failed; the file is written, the check ran
    path, tr, params = kis.asked[0]
    assert tr == "FHKST03010100" and path.endswith("inquire-daily-itemchartprice")
    assert params["FID_COND_MRKT_DIV_CODE"] == "J" and params["FID_ORG_ADJ_PRC"] == "1"
    assert (params["FID_INPUT_DATE_1"], params["FID_INPUT_DATE_2"]) == ("20261021", "20261104")
    rows = pq.read_table(tmp_path / "state" / "kr_daily_match" / "KIS-2026-11-04.parquet").to_pylist()
    got = {(r["symbol"], r["session"]): r for r in rows}
    assert got[("005930", "2026-11-04")]["close"] == 70_000 and got[("005930", "2026-11-04")]["state"] == "OK"
    assert got[("005930", "2026-11-04")]["turnover"] == 70_000_000
    assert got[("005930", "2026-11-03")]["volume"] == 900
    assert got[("000660", "2026-11-04")]["state"] == "NO_ROW" and got[("000660", "2026-11-04")]["close"] is None
    assert got[("035420", "2026-11-04")]["state"].startswith("FAILED: RuntimeError")
    assert all(r["fetched_at_ns"] > 0 for r in rows)
    [check] = proc.calls
    assert check[1:] == ["kr-daily-match", "--data-root", str(tmp_path), "--mode", "commit"]
    log = _log(tmp_path)
    assert "종목 3(기준 2026-11-03 KRX 공식 일봉)" in log and "exit=3" in log


def test_a_closed_day_is_not_written_and_an_early_run_calls_nothing(tmp_path: Path) -> None:
    refs = _refs({"2026-11-03": {"005930": (1, 1, 1, 0)}})
    # A holiday: KIS has only the days before — the session's NO_ROW is dropped, the older day kept.
    kis = _Kis({"005930": [_row("20261103", 69_000, 900)]})
    assert job.main(["--data-root", str(tmp_path), "--env-file", "", "--skip-check"], client=kis, refs=refs,
                    now=EVENING) == job.rd.EXIT_OK  # fmt: skip
    rows = pq.read_table(tmp_path / "state" / "kr_daily_match" / "KIS-2026-11-04.parquet").to_pylist()
    assert [(r["session"], r["state"]) for r in rows] == [("2026-11-03", "OK")]
    assert "NO_SESSION 2026-11-04" in _log(tmp_path)
    # 17:30 KST on the session: before the after-hours single price ends — no call.
    early = _Kis({})
    assert job.main(["--data-root", str(tmp_path), "--env-file", ""], client=early, refs=refs,
                    now=datetime(2026, 11, 4, 8, 30, tzinfo=UTC)) == job.rd.EXIT_OK  # fmt: skip
    assert early.asked == []
    # No official session in the ten days before: nothing to ask.
    assert job.main(["--data-root", str(tmp_path), "--env-file", ""], client=early, refs=_refs({}),
                    now=EVENING) == job.rd.EXIT_SOURCE  # fmt: skip


def test_every_symbol_failing_writes_nothing(tmp_path: Path) -> None:
    kis = _Kis({"005930": RuntimeError("down")})
    refs = _refs({"2026-11-03": {"005930": (1, 1, 1, 0)}})
    assert job.main(["--data-root", str(tmp_path), "--env-file", ""], client=kis, refs=refs,
                    now=EVENING) == job.rd.EXIT_SOURCE  # fmt: skip
    assert not (tmp_path / "state" / "kr_daily_match").exists()
    assert job.rows_of("x", {"output2": [{"stck_bsop_date": "20261104", "stck_oprc": "0", "stck_hgpr": "0",
                                          "stck_lwpr": "0", "stck_clpr": "0", "acml_vol": "0"}]},
                       date(2026, 11, 1), date(2026, 11, 4), 1)[0]["state"] == "NO_ROW"  # fmt: skip
